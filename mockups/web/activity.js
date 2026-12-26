// Activity, for administrators: Now playing (every session, with the server
// beside it), Tasks (the job queue), the Dashboard (over time) and History.
// Its own area, from the sidebar (the user menu on phones): index.html#activity. Loaded after
// users.js; uses window.boshAdmin and window.boshHousehold.
// specs/web.md → Activity; DESIGN.md → Activity.
(() => {
  const A = window.boshAdmin,
    H = window.boshHousehold;
  const { svg, P } = A,
    esc = escapeText;
  const view = document.querySelector("main");
  Object.assign(P, {
    play: "M8 5.5v13l10-6.5z",
    pausedMark: "M9 6.5v11 M15 6.5v11",
    buffering: "M12 3.5a8.5 8.5 0 1 0 8.5 8.5",
    away: "M12 20.5s-6.5-5.6-6.5-11a6.5 6.5 0 0 1 13 0c0 5.4-6.5 11-6.5 11z M12 7.5v.01 M12 9.5a2 2 0 1 0 0-4",
    phone: "M7.5 3h9v18h-9z M11 18h2",
    laptop: "M5 6h14v10H5z M3 19h18",
    tablet: "M5.5 3h13v18h-13z M11 18h2",
    cast: "M3 8V6h18v12h-7 M3 12a6 6 0 0 1 6 6 M3 15.5A2.5 2.5 0 0 1 5.5 18 M3 18h.01",
    stop: "M7 7h10v10H7z",
    chevdown: "M6 9.5l6 6 6-6",
    queue: "M4 6h16 M4 12h16 M4 18h10",
    wait: "M12 7.5V12l3 2 M20.5 12a8.5 8.5 0 1 1-17 0 8.5 8.5 0 0 1 17 0",
    retry: "M19.5 12a7.5 7.5 0 1 1-2.2-5.3 M19.5 4.5v4.6h-4.6",
    resume: "M8 5.5v13l10-6.5z",
    activity: "M3 12h4l3-8 4 16 3-8h4",
    history: "M4.5 12a7.5 7.5 0 1 0 2.2-5.3 M4.5 4.5v4.6h4.6 M12 8v4l3 2",
    download: "M12 4v11 M7 10.5l5 5 5-5 M5 20h14",
  });

  /* ---------- Sample data ---------- */

  // The mockup's clock: 8:42 PM on November 24, Live TV's (live.js), so a
  // channel, a recording and a connection read the same on both pages.
  const NOW = new Date("2026-11-24T20:42:00");
  const ACT = {
    state: "live", // live, empty (nothing playing or waiting: a new server), stale (live updates lost)
    stopFails: false, // the mock's switch: stopping a session fails
    open: {}, // sessions whose How it plays is open
    range: "24h",
    filters: { profile: "all", library: "all", device: "all" },
    histMore: false,
    flash: "",
    tick: 0,
  };

  const devices = {
    cast: { icon: "cast", kind: "Google Cast" },
    jellyfin: { icon: "tv", kind: "Jellyfin app" },
    browser: { icon: "laptop", kind: "Web browser" },
    tablet: { icon: "tablet", kind: "Jellyfin app" },
  };
  // Each session as the activity route gives it: who, the device and app,
  // the title, where it is, home or away, how it plays and why, the copy,
  // and what it sends. The words are the player's How it plays's (#226).
  const SESSIONS = [
    {
      id: "s-kids",
      profile: "kids",
      state: "playing",
      work: {
        title: "Toy Story 5",
        line: "2026 · Kids Movies",
        art: "backdrops/6791110621.webp",
        library: "kids-movies",
      },
      at: 41 * 60 + 10,
      length: 98 * 60,
      device: { name: "Kitchen TV", app: "Google Cast", type: "cast", note: "Cast from Study phone" },
      home: true,
      way: "Home network",
      mode: "Direct Stream",
      mbps: 9.6,
      quality: "1080p · Original",
      copy: "1080p · SDR · 9.6 Mbps",
      from: "this server",
      fromLibrary: "Kids Movies",
      why: ["Streaming: Google Cast doesn’t play Matroska (MKV), so the video and audio are copied into a stream."],
      io: [
        ["Video", "H.264 High · 1920×1080 · 8.9 Mbps", "Copied"],
        ["Audio", "English · AAC · 5.1", "Copied"],
        ["Subtitles", "Off", ""],
        ["Container", "Matroska (MKV)", "HLS, fMP4 segments"],
      ],
      by: "Copied by the transcoder: nothing is converted.",
      chosen: "Original",
      playing: "Original",
    },
    {
      id: "s-priya",
      profile: "priya",
      state: "playing",
      work: { title: "Slow Horses", line: "S5 E3 · “Tall Tales”", art: "shows/slow-horses/s5e3.jpg", library: "shows" },
      at: 23 * 60 + 10,
      length: 39 * 60,
      device: { name: "Living Room Apple TV", app: "Swiftfin 1.3", type: "jellyfin" },
      home: false,
      way: "Away from home, through Tailscale",
      address: "100.84.12.7",
      mode: "Video Transcoding",
      mbps: 11.8,
      quality: "1080p · Automatic",
      copy: "4K · Dolby Vision · 24.6 Mbps",
      from: "this server",
      fromLibrary: "Shows",
      why: [
        "Converting video: Dolby Vision profile 5 isn’t played by Swiftfin on this Apple TV.",
        "Smaller than the file: Automatic chose 1080p for this network.",
      ],
      io: [
        ["Video", "HEVC Main 10 · 3840×2160 · Dolby Vision 5 · 24.6 Mbps", "H.264 · 1080p · 11.8 Mbps · HDR to SDR"],
        ["Audio", "English · E-AC-3 · 5.1", "Copied"],
        ["Subtitles", "English · SubRip", "WebVTT, beside the stream"],
        ["Container", "Matroska (MKV)", "HLS, TS segments"],
      ],
      by: "Converted by the transcoder with Intel Quick Sync (hardware).",
      chosen: "Automatic",
      playing: "12 Mbps 1080p, sound included",
      step: "Started at 1080p, what this network carried last time.",
    },
    {
      id: "s-alex",
      profile: "alex",
      state: "playing",
      work: { title: "Tenet", line: "2020 · Movies", art: "backdrops/1538251548.webp", library: "library" },
      at: 1 * 3600 + 12 * 60 + 40,
      length: 150 * 60,
      device: { name: "Firefox on Windows", app: "Bosh", type: "browser" },
      home: true,
      way: "Home network",
      mode: "Direct Stream · Audio Transcoding",
      mbps: 54.2,
      quality: "4K · Original",
      copy: "4K · HDR10 · 54.2 Mbps",
      from: "this server",
      fromLibrary: "Movies",
      why: ["Converting audio: Dolby TrueHD isn’t played by this browser."],
      io: [
        ["Video", "HEVC Main 10 · 3840×2160 · HDR10 · 52.8 Mbps", "Copied"],
        ["Audio", "English · TrueHD Atmos · 7.1", "AAC · 5.1"],
        ["Subtitles", "Off", ""],
        ["Container", "Matroska (MKV)", "HLS, fMP4 segments"],
      ],
      by: "Audio converted by the transcoder, on the processor: it’s cheap.",
      chosen: "Original",
      playing: "Original",
    },
    {
      id: "s-grandad",
      profile: "grandad",
      state: "paused",
      work: { title: "Shrek", line: "2001 · Movies", art: "backdrops/1338530881.webp", library: "library" },
      at: 52 * 60 + 3,
      length: 90 * 60,
      device: { name: "Grandad’s iPad", app: "Infuse 8", type: "tablet" },
      home: false,
      way: "Away from home, through Tailscale Funnel",
      address: "81.2.69.142",
      mode: "Video Transcoding",
      mbps: 0,
      quality: "720p · Automatic, at most 4 Mbps",
      copy: "1080p · SDR · AV1 · 6.1 Mbps",
      from: "this server",
      fromLibrary: "Movies",
      why: [
        "Converting video: Infuse asked for H.264 or HEVC, and this copy is AV1.",
        "Smaller than the file: Automatic stepped down to 4 Mbps 720p at 7:58 PM, as the network slowed.",
      ],
      io: [
        ["Video", "AV1 · 1920×1080 · 6.1 Mbps", "H.264 · 720p · 3.8 Mbps"],
        ["Audio", "English · Opus · 5.1", ""],
        ["Subtitles", "Off", ""],
        ["Container", "Matroska (MKV)", "HLS, TS segments"],
      ],
      by: "Converted on the processor (software): Quick Sync on this computer doesn’t read AV1.",
      chosen: "Automatic",
      playing: "4 Mbps 720p, sound included",
      step: "Down to 4 Mbps 720p at 7:58 PM: the network slowed.",
    },
    {
      id: "s-jordan",
      profile: "jordan",
      state: "playing",
      work: { title: "The Hunger Games", line: "2012 · Movies", art: "backdrops/521035514.webp", library: "library" },
      at: 18 * 60 + 25,
      length: 142 * 60,
      device: { name: "Chrome on Mac", app: "Bosh", type: "browser" },
      home: true,
      way: "Home network",
      mode: "Direct Play",
      mbps: 7.4,
      quality: "1080p · Original",
      copy: "1080p · SDR · 7.4 Mbps",
      from: "this server",
      fromLibrary: "Movies",
      why: ["Direct play: this browser plays the file as it is."],
      io: [
        ["Video", "H.264 High · 1920×1080 · 7.1 Mbps", "Direct Play"],
        ["Audio", "English · AAC · Stereo", "Direct Play"],
        ["Subtitles", "Off", ""],
        ["Container", "MP4", "As it is, by byte ranges"],
      ],
      by: "",
      chosen: "Original",
      playing: "Original",
    },
    // A live channel (live.md): Robin's a few minutes behind, on the pause buffer.
    // Its length is the program's; its place, how far into it Robin is.
    {
      id: "s-live",
      profile: "robin",
      state: "playing",
      live: {
        channel: "101 World 24",
        behind: 4 * 60,
        provider: "Northwind IPTV",
        feed: "World 24 HD",
        connection: "2 of 2",
      },
      work: { title: "World Tonight", line: "Live · 101 World 24", art: "", library: "live" },
      at: 38 * 60,
      length: 60 * 60,
      device: { name: "Bedroom TV", app: "Jellyfin for Android TV 0.17", type: "jellyfin" },
      home: true,
      way: "Home network",
      mode: "Direct Stream",
      mbps: 6.4,
      quality: "1080i · Original",
      copy: "Northwind IPTV’s World 24 HD feed",
      from: "this server",
      fromLibrary: "Live TV",
      why: [
        "Streaming: a live channel always comes through the server, which keeps its pause buffer.",
        "4 minutes behind live: Robin paused at 8:34 PM and played on.",
      ],
      io: [
        ["Video", "H.264 High · 1920×1080i · 6.0 Mbps", "Copied"],
        ["Audio", "English · AAC · Stereo", "Copied"],
        ["Subtitles", "Closed captions (CEA-608)", "WebVTT, beside the stream"],
        ["Container", "MPEG-TS, from Northwind IPTV", "HLS, TS segments"],
      ],
      by: "Copied by the transcoder into the pause buffer: nothing is converted.",
      chosen: "Original",
      playing: "Original",
    },
  ];
  // The mock's "Someone starts playing".
  const ARRIVAL = {
    id: "s-robin",
    profile: "robin",
    state: "playing",
    work: {
      title: "How to Train Your Dragon",
      line: "2025 · Movies",
      art: "backdrops/1817243265.webp",
      library: "library",
    },
    at: 5,
    length: 125 * 60,
    device: { name: "Robin’s phone", app: "Bosh", type: "browser", icon: "phone" },
    home: true,
    way: "Home network",
    mode: "Direct Play",
    mbps: 12.1,
    quality: "1080p · Original",
    copy: "1080p · SDR · 12.1 Mbps",
    from: "this server",
    fromLibrary: "Movies",
    why: ["Direct play: this browser plays the file as it is."],
    io: [
      ["Video", "H.264 High · 1920×1080 · 11.8 Mbps", "Direct Play"],
      ["Audio", "English · AAC · 5.1", "Direct Play"],
      ["Subtitles", "Off", ""],
      ["Container", "MP4", "As it is, by byte ranges"],
    ],
    by: "",
    chosen: "Original",
    playing: "Original",
  };
  let sessions = SESSIONS.map((s) => ({ ...s }));
  // ?confirmed skips Confirm it's you, for review tools that open a page by its address.
  if (new URLSearchParams(location.search).has("confirmed")) mock.confirmed = true;

  // Who's looking: the owner sees every session; another administrator
  // (Jordan, the mock's switch) sees members' accounts' sessions and their
  // own account's, never the owner's or other administrators' accounts'
  // (accounts.md → Sessions). The rest of the page doesn't hint at them.
  const viewerIsOwner = () => window.boshUsers?.U.owner !== false;
  const viewer = () => (viewerIsOwner() ? "simon" : "jordan");
  const accountRole = (id) => H.mainOf(H.accountOf(H.profiles[id].account)).role;
  const sees = (profileId) => {
    if (viewerIsOwner()) return true;
    const acct = H.profiles[profileId].account;
    if (acct === H.profiles[viewer()].account) return true;
    return accountRole(profileId) === "member";
  };
  const visible = () => (ACT.state === "empty" ? [] : sessions.filter((s) => sees(s.profile)));

  /* ---------- Helpers ---------- */

  const clock = new Intl.DateTimeFormat("en-US", { hour: "numeric", minute: "2-digit" });
  const nowPlus = (s) => clock.format(new Date(NOW.getTime() + s * 1000));
  const hms = (s) => {
    s = Math.max(0, Math.round(s));
    const h = Math.floor(s / 3600),
      m = Math.floor((s % 3600) / 60),
      x = s % 60;
    return h
      ? `${h}:${String(m).padStart(2, "0")}:${String(x).padStart(2, "0")}`
      : `${m}:${String(x).padStart(2, "0")}`;
  };
  const mbps = (n) => (n === 0 ? "0" : n >= 100 ? Math.round(n) + "" : n.toFixed(1));
  const avatar = (id, size = "small") => {
    const p = H.profiles[id];
    return `<span class="hh-avatar ${size} tone-${p.tone}" aria-hidden="true">${boshInitial(p.name)}</span>`;
  };
  const nameOf = (id) => H.profiles[id].name;
  const plural = (n, one, many = one + "s") => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;
  // A steady pseudo-random series, so the mock draws the same each time.
  function series(seed, n, base, amp, wobble = 0.35) {
    let x = seed;
    const rnd = () => {
      x = (x * 9301 + 49297) % 233280;
      return x / 233280;
    };
    return Array.from({ length: n }, (_, i) =>
      Math.max(0, base + amp * Math.sin((i / n) * Math.PI * 2 + seed) + amp * wobble * (rnd() - 0.5) * 2),
    );
  }

  // An empty state, as DESIGN.md → Empty draws it, with Activity's icons.
  const empty = (icon, title, line, action = "") =>
    `<section class="empty-state"><svg aria-hidden="true" viewBox="0 0 24 24"><path d="${P[icon]}"/></svg><h2>${esc(title)}</h2><p>${esc(line)}</p>${action}</section>`;

  /* ---------- The page's frame ---------- */

  const tabs = [
    ["", "Now playing"],
    ["tasks", "Tasks"],
    ["downloads", "Downloads"],
    ["dashboard", "Dashboard"],
    ["history", "History"],
  ];
  function frame(current, body) {
    const playing = visible().length;
    const live =
      ACT.state === "stale"
        ? `<span class="live is-stale">Updated at ${nowPlus(-60)}</span>`
        : `<span class="live">Live</span>`;
    // Tasks' actions are at the far right: a remote meets them by row, as Settings' controls (tv.js).
    return `<div class="act"${current === "tasks" ? " data-nav-rows" : ""}>
      <div class="act-head"><div><h1 tabindex="-1">Activity</h1></div>${live}</div>
      <nav class="section-links act-tabs" aria-label="Activity">${tabs.map(([id, label]) => `<a href="#activity${id ? "/" + id : ""}"${id === current ? ' aria-current="page"' : ""}>${label}${id === "" ? ` <span class="count">${playing}</span>` : id === "downloads" ? ` <span class="count">${dlQueue().length}</span>` : ""}</a>`).join("")}</nav>
      ${ACT.state === "stale" ? `<div class="notice trouble" role="status">${svg("offline")}<div><p><strong>Live updates stopped.</strong> What’s here was up to date at ${nowPlus(-60)}. Bosh is trying again.</p><button type="button" class="btn secondary small" data-act-retry>Try now</button></div></div>` : ""}
      ${ACT.flash ? `<p class="notice done flash" role="status">${svg("check")}<span>${ACT.flash}</span></p>` : ""}
      ${body}
    </div>`;
  }

  /* ---------- Now playing ---------- */

  function totals(list) {
    const playing = list.length,
      paused = list.filter((s) => s.state === "paused").length;
    const sent = list.reduce((t, s) => t + s.mbps, 0),
      away = list.filter((s) => !s.home).reduce((t, s) => t + s.mbps, 0);
    const transcoder = list.filter((s) => s.mode !== "Direct Play").length,
      video = list.filter((s) => /Video/.test(s.mode)).length;
    return `<dl class="stat-strip" aria-label="Now">
      <div><dt>Playing</dt><dd><span class="num" data-t="playing">${playing}</span>${paused ? `<small>${paused} paused</small>` : ""}</dd></div>
      <div><dt>Sending</dt><dd><span class="num" data-t="sent">${mbps(sent)}</span> Mbps${away ? `<small><span class="num" data-t="away">${mbps(away)}</span> away from home</small>` : ""}</dd></div>
      <div><dt>Transcoder</dt><dd><span class="num">${transcoder}</span> ${transcoder === 1 ? "session" : "sessions"}${transcoder ? `<small>${video ? `${video} converting video` : "none converting video"}</small>` : ""}</dd></div>
    </dl>`;
  }

  const devIcon = (s) => s.device.icon || devices[s.device.type].icon;
  function card(s) {
    const pct = Math.min(100, (s.at / s.length) * 100);
    const open = !!ACT.open[s.id];
    const who = nameOf(s.profile);
    const state =
      s.state === "paused"
        ? `<span class="sess-state">${svg("pausedMark")}Paused</span>`
        : s.state === "buffering"
          ? `<span class="sess-state">${svg("buffering", "spin")}Buffering</span>`
          : "";
    return `<li class="sess${s.fresh ? " is-new" : ""}" id="${s.id}" aria-label="${esc(s.work.title)}: ${esc(who)} on ${esc(s.device.name)}">
      <div class="sess-art">
        ${s.work.art ? `<img src="${s.work.art}" alt="" loading="lazy" onerror="this.remove()">` : s.live ? `<span class="sess-channel" aria-hidden="true">${esc(s.live.channel.split(" ")[0])}</span>` : ""}
        ${state}
        <div class="sess-title"><strong id="${s.id}-t">${esc(s.work.title)}</strong><small>${esc(s.work.line)}</small></div>
        ${s.live ? `<span class="sess-time sess-live">${s.live.behind ? `${Math.round(s.live.behind / 60)} min behind live` : "Live"}</span>` : `<span class="sess-time" aria-hidden="true"><span data-pos>${hms(s.at)}</span> / ${hms(s.length)}</span>`}
        <div class="sess-progress" role="progressbar" aria-label="${esc(s.work.title)}: where ${esc(who)} is" aria-valuemin="0" aria-valuemax="${s.length}" aria-valuenow="${Math.round(s.at)}" aria-valuetext="${hms(s.at)} of ${hms(s.length)}"><span style="width:${pct}%"></span></div>
      </div>
      <div class="sess-body">
        <div class="sess-who">${avatar(s.profile)}<span class="sess-who-text"><strong>${esc(who)}</strong><small>${svg(devIcon(s))}${esc(s.device.name)} · ${esc(s.device.app)}</small></span>
          ${where(s)}</div>
        <div class="sess-how"><span class="mode-pill">${esc(s.mode)}</span><span class="sess-quality">${esc(s.quality)}${s.state === "paused" ? "" : ` · <span data-mbps>${mbps(s.mbps)}</span> Mbps${ACT.state === "stale" ? "" : " now"}`}</span></div>
        <p class="sess-copy">${s.live ? `From ${esc(s.copy)}, connection ${esc(s.live.connection)}` : `From ${esc(s.copy)}${s.from === "this server" ? "" : ` on ${esc(s.from)}`}`}</p>
      </div>
      <div class="sess-foot">
        <button type="button" class="btn quiet" data-sess-details="${s.id}" aria-expanded="${open}" aria-controls="${s.id}-d">How it plays${svg("chevdown", "chev")}</button>
        <button type="button" class="btn quiet" data-sess-stop="${s.id}">${svg("stop")}Stop…</button>
      </div>
      <div class="sess-details" id="${s.id}-d"${open ? "" : " hidden"}>
        <h3>Why</h3><ul>${s.why.map((w) => `<li>${esc(w)}</li>`).join("")}</ul>
        <h3>What goes in and comes out</h3>
        <table class="io"><thead><tr><th scope="col"><span class="adm-sr">Stream</span></th><th scope="col">In</th><th scope="col">Out</th></tr></thead>
          <tbody>${s.io.map(([k, a, b]) => `<tr><th scope="row">${k}</th><td>${esc(a)}</td><td>${esc(b || "—")}</td></tr>`).join("")}</tbody></table>
        ${s.by ? `<p class="hint">${esc(s.by)}</p>` : ""}
        <h3>Quality and the way here</h3>
        <dl class="sess-facts"><dt>Chosen</dt><dd>${esc(s.chosen)}</dd><dt>Playing</dt><dd>${esc(s.playing)}</dd>${s.step ? `<dt>Last step</dt><dd>${esc(s.step)}</dd>` : ""}<dt>Network</dt><dd>${esc(s.way)}${s.address ? `, ${PLC().place(s.address).kind === "country" ? PLC().line(s.address) : `<span class="mono">${esc(s.address)}</span>`}` : ""}</dd>${s.device.note ? `<dt>Device</dt><dd>${esc(s.device.note)}</dd>` : ""}${s.live ? `<dt>Channel</dt><dd>${esc(s.live.channel)}, from ${esc(possessive(s.live.provider, "’"))} ${esc(s.live.feed)} feed</dd>` : `<dt>Copy</dt><dd>${esc(s.copy)}, in ${esc(s.fromLibrary)} on ${esc(s.from)}</dd>`}<dt>Started</dt><dd>${nowPlus(-s.at - 120)}</dd></dl>
      </div>
    </li>`;
  }

  // The server's own numbers: machine-wide, never per account.
  const SERVER = {
    cpuHost: series(7, 60, 30, 9),
    cpuBosh: series(3, 60, 19, 6),
    memHost: series(11, 60, 9.6, 0.4, 0.2),
    memBosh: series(5, 60, 1.35, 0.08, 0.2),
  };
  function spark(host, bosh, max, label) {
    const n = host.length,
      w = 240,
      h = 40,
      x = (i) => (i / (n - 1)) * w,
      y = (v) => h - (v / max) * (h - 2) - 1;
    const area = `M0 ${h} ` + host.map((v, i) => `L${x(i).toFixed(1)} ${y(v).toFixed(1)}`).join(" ") + ` L${w} ${h}Z`;
    const line = bosh.map((v, i) => `${i ? "L" : "M"}${x(i).toFixed(1)} ${y(v).toFixed(1)}`).join(" ");
    return `<svg class="spark" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none" role="img" aria-label="${label}"><path class="area" d="${area}"/><line class="base" x1="0" x2="${w}" y1="${h}" y2="${h}"/><path class="line" d="${line}"/></svg>
      <div class="spark-ends" aria-hidden="true"><span>An hour ago</span><span>Now</span></div>`;
  }
  // A sparkline shows the shape: its top is the hour's highest, rounded up to a tenth.
  const sparkMax = (a) => Math.min(100, Math.ceil((Math.max(...a) * 1.15) / 10) * 10);
  const disks = () => [
    { path: "/volume1", what: "Data folder and transcoding", free: 214, total: 3600 },
    { path: "/volume2", what: "Movies, Shows and Kids Movies", free: 1240, total: 7300 },
    {
      path: "/volumeUSB1",
      what: "Backups",
      free: 3.8,
      total: 500,
      warn: "Space is low. What counts as low is set in Settings → Playback. Backups may not fit: make room, or keep them on a bigger disk.",
    },
  ];
  const gb = (n) =>
    n >= 1000 ? `${(n / 1000).toFixed(1)} TB` : n >= 10 ? `${Math.round(n)} GB` : `${n.toFixed(1)} GB`;
  function serverAside() {
    const idle = ACT.state === "empty";
    const cH = idle ? series(2, 60, 6, 2) : SERVER.cpuHost,
      cB = idle ? series(9, 60, 2, 1) : SERVER.cpuBosh;
    const last = (a) => a[a.length - 1];
    const conv = idle ? { streams: 0, video: 0, hw: 0, sw: 0 } : { streams: 4, video: 2, hw: 1, sw: 1 };
    const mH = idle ? series(13, 60, 4.1, 0.1, 0.2) : SERVER.memHost,
      mB = idle ? series(7, 60, 0.42, 0.02, 0.2) : SERVER.memBosh;
    const memTop = Math.ceil(Math.max(...mH) * 1.15);
    return `<aside class="srv" aria-labelledby="srv-h">
      <h2 id="srv-h">The server</h2><p class="srv-sub">All of it, whoever is watching. The last hour.</p>
      <div class="srv-part">
        <p class="srv-label">Processor</p>
        <p class="srv-pair"><span class="key k-host">This computer <b data-cpu-host>${Math.round(last(cH))}%</b></span><span class="key">Bosh <b data-cpu-bosh>${Math.round(last(cB))}%</b></span></p>
        <div data-spark-cpu>${spark(cH, cB, sparkMax(cH), `Processor over the last hour: this computer ${Math.round(last(cH))}% now, Bosh ${Math.round(last(cB))}% now`)}</div>
      </div>
      <div class="srv-part">
        <p class="srv-label">Memory</p>
        <p class="srv-pair"><span class="key k-host">This computer <b>${last(mH).toFixed(1)} of 16 GB</b></span><span class="key">Bosh <b>${last(mB).toFixed(1)} GB</b></span></p>
        ${spark(mH, mB, memTop, `Memory over the last hour: this computer ${last(mH).toFixed(1)} of 16 GB, Bosh ${last(mB).toFixed(1)} GB`)}
        <p class="srv-note">Bosh is the server, its transcoder and the FFmpeg it runs.</p>
      </div>
      <div class="srv-part">
        <p class="srv-label">Transcoder <a href="#settings/playback">Its limits</a></p>
        <ul class="meters">
          <li><span class="m-name">Sessions</span><span class="m-fig">${conv.streams} of 8</span><span class="m-bar" role="meter" aria-label="Transcoder sessions" aria-valuemin="0" aria-valuemax="8" aria-valuenow="${conv.streams}" aria-valuetext="${conv.streams} of 8"><span style="width:${(conv.streams / 8) * 100}%"></span></span></li>
          <li><span class="m-name">Converting video</span><span class="m-fig">${conv.video} of 4</span><span class="m-bar" role="meter" aria-label="Converting video" aria-valuemin="0" aria-valuemax="4" aria-valuenow="${conv.video}" aria-valuetext="${conv.video} of 4"><span style="width:${(conv.video / 4) * 100}%"></span></span></li>
        </ul>
        <p class="srv-note">${conv.video ? `${conv.hw} with Intel Quick Sync (hardware), ${conv.sw} on the processor.` : "Intel Quick Sync is ready for hardware conversions."}</p>
      </div>
      ${liveConnections(idle)}
      <div class="srv-part">
        <p class="srv-label">Free space <a href="#settings/server">Storage</a></p>
        <ul class="meters">${disks()
          .map((d) => {
            const low = d.free < 5;
            return `<li class="${low ? "is-low" : ""}"><span class="m-name" title="${esc(d.what)}">${esc(d.what)}</span><span class="m-fig">${gb(d.free)} free</span><span class="m-bar" role="meter" aria-label="${esc(d.what)}: space used" aria-valuemin="0" aria-valuemax="${d.total}" aria-valuenow="${d.total - d.free}" aria-valuetext="${gb(d.free)} free of ${gb(d.total)}"><span style="width:${(1 - d.free / d.total) * 100}%"></span></span>${low ? `<span class="m-warn">${svg("alert")}${esc(d.warn)}</span>` : ""}</li>`;
          })
          .join("")}</ul>
      </div>
    </aside>`;
  }

  // Live TV's connections, by provider (live.md → Connections): in use
  // against each one's limit. The reserve is kept for this home: paired
  // servers never take it. At 8:42 PM, Live TV's clock, Robin's channel is
  // running, and so are the recordings Live TV's guide shows as recording
  // now, each on the first of its channel's feeds with a connection free
  // (one with none free is missed). Who holds them is named only where the
  // viewer may see that account's sessions; the counts are everyone's.
  const listOf = new Intl.ListFormat("en-US", { type: "conjunction" });
  function liveConnections(idle) {
    const L = window.boshLive;
    if (!L || L.S.noProviders) return "";
    // With the large lineup's provider, when the mockup's control has it on.
    const providers = L.S.big === "off" ? L.PROVIDERS : [...L.PROVIDERS, L.BIG.provider];
    const limit = Object.fromEntries(providers.map((p) => [p.id, p.limit]));
    const inUse = { iptv: 0, hdhr: 0, m3u: 0 };
    const take = (feeds) => {
      const f = feeds.find((f) => (inUse[f.prov] || 0) < (limit[f.prov] || 0));
      if (f) inUse[f.prov] = (inUse[f.prov] || 0) + 1;
      return !!f;
    };
    const live = idle ? [] : sessions.filter((s) => s.live && take([{ prov: "iptv" }]));
    const recs = idle
      ? []
      : L.CH.flatMap((c) => {
          const p = L.onNow(c);
          return p && L.recNow(p) && take(c.feeds) ? [{ c, p, by: L.ruleOf(p)?.by || L.mockProfile() }] : [];
        });
    const watching = live
      .filter((s) => sees(s.profile))
      .map((s) => `${esc(H.profiles[s.profile].name)} on ${esc(s.live.channel)}`);
    const recording = recs
      .filter((x) => !H.profiles[x.by] || sees(x.by))
      .map(({ c, p }) => `${esc(p.title)} on ${esc(c.num)} ${esc(c.name)}`);
    const anyInUse = live.length || recs.length;
    const who = [
      watching.length ? `${listOf.format(watching)}.` : "",
      recording.length ? `Recording ${listOf.format(recording)}.` : "",
      anyInUse
        ? watching.length + recording.length === live.length + recs.length
          ? ""
          : watching.length || recording.length
            ? "The others are held by accounts you don’t manage."
            : "In use by accounts you don’t manage."
        : "No one is watching or recording.",
    ]
      .filter(Boolean)
      .join(" ");
    return `<div class="srv-part">
        <p class="srv-label">Live TV connections <a href="#settings/live-tv">Providers</a></p>
        <ul class="meters">${providers
          .map((p) => {
            const n = inUse[p.id] || 0;
            return `<li><span class="m-name">${esc(p.name)}</span><span class="m-fig">${n} of ${p.limit}</span><span class="m-bar" role="meter" aria-label="${esc(p.name)}: connections in use" aria-valuemin="0" aria-valuemax="${p.limit}" aria-valuenow="${n}" aria-valuetext="${n} of ${p.limit}${p.reserve ? `, ${p.reserve} kept for this home` : ""}"><span style="width:${(n / p.limit) * 100}%"></span></span></li>`;
          })
          .join("")}</ul>
        <p class="srv-note">${who} One of Northwind IPTV’s is kept for this home: paired servers never use it.</p>
      </div>`;
  }

  // Home, or away: a country's name when the list places the address
  // (places.js), cut in the pill if it's long, and whole in the details.
  const PLC = () => window.boshPlaces;
  function where(s) {
    if (s.home) return `<span class="where is-home">${svg("home")}Home</span>`;
    const p = PLC().place(s.address);
    return p.kind === "country"
      ? `<span class="where" title="${esc(p.name)}">${svg("away")}<span class="adm-sr">Away, </span><span class="where-name">${esc(p.name)}</span></span>`
      : `<span class="where">${svg("away")}Away</span>`;
  }
  function nowPage() {
    const list = [...visible()].sort((a, b) => a.at - b.at); // newest first
    const cards = list.length
      ? `<ul class="sess-grid" aria-label="Sessions">${list.map(card).join("")}</ul>`
      : empty(
          "film",
          "Nothing’s playing",
          "When someone plays something, it shows here: who, what, on which device and how it plays.",
          ACT.state === "empty" ? "" : `<a class="empty-link" href="#activity/history">See what was watched</a>`,
        );
    // What needs a look comes first, not at the foot of The server.
    const low = disks()
      .filter((d) => d.free < 5)
      .map(
        (d) =>
          `<div class="notice caution">${svg("alert")}<div><p><strong>The ${esc(d.what)} disk has ${gb(d.free)} free.</strong> ${esc(d.warn)}</p><a class="btn secondary small" href="#settings/server">Storage</a></div></div>`,
      )
      .join("");
    return frame(
      "",
      `${totals(list)}${low}<div class="np"><div>${cards}${PLC().credit(list.map((x) => x.address))}</div>${serverAside()}</div>`,
    );
  }

  /* ---------- Stopping a session ---------- */

  const presets = ["The server is restarting in a few minutes.", "Someone else needs the stream.", "Time for bed."];
  function stopDialog(id) {
    const s = sessions.find((x) => x.id === id);
    if (!s) return;
    const who = nameOf(s.profile);
    const shows =
      s.device.type === "cast"
        ? `${esc(s.device.name)} can’t show a message: it stops without one.`
        : s.device.type === "browser"
          ? `${esc(who)} sees it in the player.`
          : `${esc(s.device.app.replace(/ [\d.]+$/, ""))} shows it where it can; it stops either way.`;
    A.openDialog(
      `${A.closeX()}<h2 id="adm-dialog-title">Stop ${esc(possessive(who, "’"))} ${esc(s.work.title)}?</h2>
      <p class="dialog-lede">It stops on ${esc(s.device.name)}, where it is. ${esc(who)} can play it again from there.</p>
      <form id="stop-form" novalidate>
        <fieldset class="choice" style="margin-top:20px;border:0;padding:0"${s.device.type === "cast" ? " disabled" : ""}><legend>A message for ${esc(who)}</legend>
          <label><input type="radio" name="stop-msg" value="" checked><span>No message</span></label>
          ${presets.map((p, i) => `<label><input type="radio" name="stop-msg" value="${i}"><span>${esc(p)}</span></label>`).join("")}
          <label><input type="radio" name="stop-msg" value="own"><span>Your own words</span></label>
        </fieldset>
        <div class="field" id="stop-own" hidden style="margin-top:8px"><label for="stop-text">Message</label><textarea id="stop-text" rows="2" maxlength="200" aria-describedby="stop-text-hint"></textarea><p class="hint" id="stop-text-hint">Up to 200 characters.</p></div>
        <p class="hint" style="margin-top:12px">${shows}</p>
        <div class="notice problem" id="stop-err" role="alert"></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary" id="stop-go">${svg("stop")}Stop ${esc(s.work.title)}</button></div>
      </form>`,
      false,
    );
    const d = A.dialogEl();
    d.querySelector('[name="stop-msg"]').focus();
    d.querySelector("#stop-form").onchange = () => {
      const own = d.querySelector('[name="stop-msg"]:checked').value === "own";
      d.querySelector("#stop-own").hidden = !own;
    };
    d.querySelector("#stop-form").onsubmit = (e) => {
      e.preventDefault();
      if (d.querySelector("#stop-go").getAttribute("aria-disabled") === "true") return;
      const v = d.querySelector('[name="stop-msg"]:checked')?.value ?? "";
      const text =
        s.device.type === "cast"
          ? ""
          : v === "own"
            ? d.querySelector("#stop-text").value.trim()
            : v === ""
              ? ""
              : presets[v];
      const go = d.querySelector("#stop-go");
      go.setAttribute("aria-disabled", "true");
      go.innerHTML = `${svg("busy", "spin")}Stopping…`;
      A.later(() => {
        if (ACT.stopFails) {
          go.removeAttribute("aria-disabled");
          go.innerHTML = `${svg("stop")}Try again`;
          d.querySelector("#stop-err").innerHTML =
            `${svg("alert")}<span>${esc(s.device.name)} didn’t answer. Without its reports, the session ends on its own within 90 seconds.</span>`;
          return;
        }
        A.closeDialog();
        const el = document.getElementById(s.id);
        const done = () => {
          sessions = sessions.filter((x) => x.id !== s.id);
          ACT.flash = `Stopped ${esc(s.work.title)} on ${esc(s.device.name)}.${text ? ` ${esc(who)} sees “${esc(text)}”` : ""}`;
          ACT.flashAt = location.hash;
          if (!location.hash.startsWith("#activity")) return;
          render(["activity"]);
          view.querySelector("h1")?.focus();
        };
        if (el && !matchMedia("(prefers-reduced-motion: reduce)").matches) {
          el.classList.add("is-leaving");
          setTimeout(done, 350);
        } else done();
      }, 700);
    };
  }

  /* ---------- Tasks ---------- */

  // One row per kind of work, not the queue: what it's doing in plain
  // words, how far a backlog has got, what happened last, and its actions
  // in one place. Then what's coming, the last 24 hours, and Past runs, a
  // row per finished job from the server's job record.
  const TK = {
    scene: "evening", // evening, quiet, yield, paused, failed, idle, notranscoder (the mock's switch)
    asked: false, // seek previews: Make them now
    paused: {}, // kinds paused here, beside the scene's
    retried: {}, // failures tried again: "made", or "again" when they failed the same way
    retrying: {}, // failures being tried again: "line" while in line, else how far, in %
    kind: "all", // Past runs' filters
    failedOnly: false,
    more: false,
    open: {}, // Past runs' folded runs, opened
    named: {}, // how many more of a run's videos Show more has brought
    offline: false, // the failures' folder is offline: they can't be tried again
    untried: {}, // failures asked to be tried again that couldn't be
  };
  const num = (n) => n.toLocaleString("en-US");
  const quiet = () => A.quietHours?.() || { from: "3:00 AM", to: "7:00 AM" };
  const hourOf = (t) => {
    const [, h, ap] = t.match(/(\d+):\d+\s(AM|PM)/);
    return (+h % 12) + (ap === "PM" ? 12 : 0);
  };
  const hourName = (h) => {
    h = ((h % 24) + 24) % 24;
    return `${h % 12 || 12} ${h < 12 ? "AM" : "PM"}`;
  };
  // "3–7 AM", or "11 PM–4 AM" across noon or midnight.
  function quietShort() {
    const f = hourOf(quiet().from),
      t = hourOf(quiet().to);
    const ap = (h) => (h < 12 ? "AM" : "PM");
    return ap(f) === ap(t) ? `${f % 12 || 12}–${t % 12 || 12} ${ap(t)}` : `${hourName(f)}–${hourName(t)}`;
  }
  const quietLen = () => (hourOf(quiet().to) - hourOf(quiet().from) + 24) % 24 || 24;
  const nightScene = () => TK.scene === "quiet" || TK.scene === "yield";
  const fresh = () => ACT.state === "empty";

  // Seek previews' backlog: 7,162 videos in Movies and TV Shows on /volume1.
  const VIDEOS = 7162;
  const PREV = { total: VIDEOS, done: 941, tonight: 38, perNight: 134 };
  // How far the video it's on has got, from the transcoder's progress: the figure
  // updates as it goes (quietly, never announced), and starts again for the next.
  const PREV_ON = { quiet: 38, asked: 71 };
  const pct = (n) => `${n}\u00a0%`;
  const prevDone = () => (TK.scene === "idle" ? PREV.total : PREV.done + (nightScene() ? PREV.tonight : 0));
  const prevLeft = () => PREV.total - prevDone();
  const nights = () => Math.ceil(prevLeft() / PREV.perNight);

  // The failures the job record keeps, as Past runs lists them.
  const FAILS = [
    {
      id: "f1",
      kind: "previews",
      at: "2026-11-24T04:31",
      subject: "Shrek (2001)",
      path: "/volume1/media/Movies/Shrek (2001)/Shrek.avi",
      why: "Its video is in an old format the transcoder can’t read (DivX 3).",
    },
    {
      id: "f2",
      kind: "previews",
      at: "2026-11-24T05:02",
      subject: "The X-Files S07E12 · “X-Cops”",
      path: "/volume1/media/TV Shows/The X-Files/Season 07/The X-Files S07E12.mkv",
      why: "The video stops 31 minutes in, though the file says it runs 44: it may not have finished copying.",
      works: true, // finished copying since, so trying again makes them
    },
    {
      id: "f3",
      kind: "previews",
      at: "2026-11-24T05:47",
      subject: "Home Alone 2: Lost in New York (1992)",
      path: "/volume1/media/Movies/Home Alone 2 (1992)/Home Alone 2.mkv",
      why: "The file looks damaged: its video couldn’t be read.",
    },
    {
      id: "f4",
      kind: "read",
      at: "2026-11-24T20:31",
      subject: "Fall 2 (2026)",
      path: "/volume1/media/Movies/Fall 2 (2026)/Fall 2.mkv",
      why: "The disk reported an error while reading it.",
    },
  ];
  // A folder or a guide that couldn't be read is said until it can be, whichever were read since: `says` is the row's.
  const UNREAD = [
    {
      id: "u1",
      kind: "scan",
      at: "2026-11-24T14:12",
      subject: "Movies",
      sum: "Can’t read Zodiac (2007)",
      says: "Movies: 1 folder can’t be read",
    },
    {
      id: "u2",
      kind: "guide",
      at: "2026-11-24T17:58",
      subject: "Northwind IPTV",
      sum: "The guide couldn’t be read. There’s nothing at its address or path.",
      says: "Northwind IPTV: The guide couldn’t be read. There’s nothing at its address or path.",
    },
  ];
  const unreadOf = (kind) =>
    TK.scene === "failed" && !fresh() ? UNREAD.find((u) => u.kind === kind)?.says : undefined;
  // Why failures asked to be tried again couldn't be.
  const untriedWords = (list) =>
    `${list.length} couldn’t be tried: ${list.length === 1 ? "its folder is" : "their folders are"} offline.`;
  // When the mock's Try again finishes.
  const RETRY_AT = "2026-11-24T21:02";
  const failsOf = (kind) =>
    TK.scene === "failed" && !fresh() ? FAILS.filter((f) => f.kind === kind && TK.retried[f.id] !== "made") : [];

  // The kinds, most urgent first, as rows sort within each group: the way
  // work flows (found, read, identified, given artwork), the guide that
  // recordings need, the server's own upkeep, and seek previews last, as
  // they wait for quiet hours.
  const KINDS = [
    { id: "scan", name: "Scans" },
    { id: "read", name: "Reading files" },
    { id: "identify", name: "Identifying" },
    { id: "artwork", name: "Artwork" },
    { id: "guide", name: "Live TV guide" },
    { id: "backup", name: "Backups" },
    // Converted downloads (playback.downloads), and clearing up what
    // they leave (playback.downloads_clear_up): the queue itself is
    // Activity → Downloads.
    { id: "dlconvert", name: "Converting downloads" },
    { id: "dlclear", name: "Clearing up downloads" },
    // Ordering has no card (its runs show in Past runs): it decides nothing the owner does.
    { id: "order", name: "Ordering background work", noCard: true },
    // Nor has counting what's been watched, nor a place in Past runs' choice: it keeps browsing
    // by it quick and decides nothing either, so its runs show only under All kinds.
    { id: "watch", name: "Counting what’s been watched", noCard: true, noChoice: true },
    // Nor has tuning the database.
    { id: "tune", name: "Tuning the database", noCard: true, noChoice: true },
    // Nor has clearing unused pictures: Coming up says when it's next.
    { id: "pictures", name: "Clearing unused pictures", noCard: true, noChoice: true },
    { id: "previews", name: "Seek previews" },
  ];
  const kindName = (id) => KINDS.find((k) => k.id === id).name;
  const isPaused = (id) => !!TK.paused[id] || (id === "previews" && TK.scene === "paused");
  // Every row's actions are the same quiet text buttons, each named with its kind ("Pause Scans").
  const pauseBtn = (id) =>
    isPaused(id)
      ? `<button type="button" class="btn quiet small" data-tk-pause="${id}" aria-label="Resume ${esc(kindName(id))}">Resume</button>`
      : `<button type="button" class="btn quiet small" data-tk-pause="${id}" aria-label="Pause ${esc(kindName(id))}">Pause</button>`;
  const historyBtn = (id) =>
    `<button type="button" class="btn quiet small" data-tk-history="${id}" aria-label="${esc(kindName(id))}: its past runs">Past runs</button>`;

  // What a card says: its state with an icon, a line under it, progress,
  // what happened last, failures and actions.
  function kindState(id) {
    const paused = isPaused(id);
    const pausedBy = TK.paused[id] || `By Simon, today at 7:12 PM. Nothing more is made until it’s resumed.`;
    // A kind with a backlog says it's up to date; a scheduled one says when it's next.
    // Either way it has nothing to pause, so its card keeps only Past runs.
    const done = (last) => ({ icon: "check", tone: "done", state: "Up to date", last: `Last ran ${last}` });
    const next = (at, last) => ({
      icon: "clock",
      tone: "done",
      state: /^\d/.test(at) ? `Next at ${at}` : `Next ${at}`,
      last,
    });
    if (fresh() && id !== "backup" && id !== "guide")
      return { icon: "minus", tone: "idle", state: "Nothing to do yet", last: "Hasn’t run yet" };
    if (id === "previews") {
      const progress = { done: prevDone(), total: PREV.total, unit: "videos" };
      const lastNight = `Last ran last night, ${quietShort()}: made ${PREV.perNight - 2}`;
      // While it's working, "Last ran" would read as stale: just say what last night made.
      const madeLastNight = `Last night, ${quietShort()}: made ${PREV.perNight - 2}`;
      if (TK.scene === "notranscoder")
        return {
          icon: "alert",
          tone: "problem",
          state: "Can’t run without the transcoder",
          line: "Bosh can’t find FFmpeg on this server.",
          progress,
          last: lastNight,
          actions: `<a class="btn quiet small" href="#settings/playback" aria-label="Seek previews: transcoder settings">Transcoder settings</a>`,
        };
      if (TK.scene === "idle")
        return {
          icon: "check",
          tone: "done",
          state: "Up to date",
          line: PREV.total === 1 ? "The one video has them." : `All ${num(PREV.total)} videos have them.`,
          last: `Last ran Nov 22, ${quiet().from}–${PREV.total === 1 ? "3:02" : "5:12"}\u00a0AM: made ${PREV.total === 1 ? "1" : "the last 214"}`,
        };
      if (paused)
        return {
          icon: "pause",
          tone: "paused",
          state: "Paused",
          line: pausedBy,
          progress: { ...progress, eta: false },
          last: lastNight,
          actions: pauseBtn(id),
        };
      if (TK.asked)
        return {
          icon: "busy",
          tone: "busy",
          state: "Making them now, as you asked",
          line: `Working on The X-Files S06E14, ${pct(PREV_ON.asked)}. It still gives way when something plays.`,
          progress,
          last: madeLastNight,
          actions: `<button type="button" class="btn quiet small" data-tk-quiet aria-label="Seek previews: back to quiet hours">Back to quiet hours</button>${pauseBtn(id)}`,
        };
      if (TK.scene === "quiet")
        return {
          icon: "busy",
          tone: "busy",
          state: "Working on The X-Files S06E14",
          pct: PREV_ON.quiet,
          line: `In quiet hours, until ${quiet().to}. ${PREV.tonight} made tonight.`,
          progress,
          last: madeLastNight,
          actions: pauseBtn(id),
        };
      if (TK.scene === "yield")
        return {
          icon: "wait",
          tone: "waiting",
          state: "Giving way: something’s playing",
          line: "It picks up a minute after playback stops.",
          progress,
          last: lastNight,
          actions: pauseBtn(id),
        };
      return {
        icon: "clock",
        tone: "waiting",
        state: `Waits for quiet hours, ${quietShort()}`,
        progress,
        last: lastNight,
        fails: failsOf(id),
        actions: `<button type="button" class="btn quiet small" data-tk-now aria-label="Seek previews: make them now">Make them now</button><a class="btn quiet small" href="#settings/server" aria-label="Seek previews: change quiet hours">Change quiet hours</a>${pauseBtn(id)}`,
      };
    }
    if (paused)
      return {
        icon: "pause",
        tone: "paused",
        state: "Paused",
        line: TK.paused[id],
        actions: pauseBtn(id),
      };
    const night = nightScene();
    switch (id) {
      case "scan":
        // A scan names its library; the folder's path is in its tooltip and in Past runs.
        return TK.scene === "evening"
          ? {
              icon: "busy",
              tone: "busy",
              state: "Working on TV Shows",
              title: "/volume1/data/media/tv",
              last: "Last ran 8:30 PM: 2 new files in TV Shows",
              actions: pauseBtn(id),
            }
          : {
              ...done(night ? "2:30 AM: nothing new" : "8:30 PM: 2 new files in TV Shows"),
              ...(unreadOf(id) && { state: "Up to date, but for 1 folder", unread: unreadOf(id) }),
            };
      case "read":
        return {
          // What a run did, then how many it couldn't, if any.
          ...done(`8:31 PM: read 2 new files${failsOf(id).length ? `, but ${failsOf(id).length} failed` : ""}`),
          fails: failsOf(id),
        };
      case "identify":
        return { ...done("8:31 PM: matched 2 episodes of The X-Files") };
      case "artwork":
        return TK.scene === "evening" || TK.scene === "failed" || TK.scene === "paused"
          ? {
              icon: "busy",
              tone: "busy",
              state: "Working on Slow Horses, season 5",
              progress: { done: 12, total: 76, unit: "pictures", eta: false },
              last: "Last ran 8:31 PM: 9 pictures for The X-Files",
              actions: pauseBtn(id),
            }
          : done("8:33 PM: 76 pictures for Slow Horses");
      case "order":
        return {
          ...done(
            TK.scene === "idle"
              ? "8:00 PM: nothing waiting to put in order"
              : `${night ? "3:00 AM" : "8:00 PM"}: put ${num(prevLeft())} videos in order, likeliest to be watched first`,
          ),
        };
      case "backup":
        return fresh()
          ? { ...next("tonight, 3:00\u00a0AM", "Hasn’t run yet"), actions: backupBtn() }
          : {
              ...next(
                "tonight, 3:00\u00a0AM",
                `Last ran ${night ? "" : "this morning, "}3:00 AM: 418\u00a0MB, checked`,
              ),
              actions: backupBtn(),
            };
      // One download conversion at a time, giving way to playback; what
      // waits for it, and for whom, is the queue's (Activity → Downloads).
      case "dlconvert": {
        const lastTenet = "Last ran 7:05 PM: Tenet at 720p, for Alex";
        const queue = `<a class="btn quiet small" href="#activity/downloads" aria-label="Converting downloads: see the queue">See the queue</a>`;
        if (TK.scene === "idle") return { ...done("7:05 PM: Tenet at 720p, for Alex") };
        if (TK.scene === "notranscoder")
          return {
            icon: "alert",
            tone: "problem",
            state: "Can’t run without the transcoder",
            line: "Bosh can’t find FFmpeg on this server.",
            last: lastTenet,
            actions: `<a class="btn quiet small" href="#settings/playback" aria-label="Converting downloads: transcoder settings">Transcoder settings</a>${queue}`,
          };
        if (TK.scene === "dlroom")
          return {
            icon: "wait",
            tone: "waiting",
            state: "Waiting for room",
            line: "Sense and Sensibility needs 5.2 GB, and the space for downloads has 1.2 GB left. Bosh looks again every 10 minutes.",
            last: lastTenet,
            actions: `<a class="btn quiet small" href="#settings/playback" aria-label="Converting downloads: change the space for downloads">Change the space</a>${queue}`,
          };
        if (TK.scene === "yield")
          return {
            icon: "wait",
            tone: "waiting",
            state: "Giving way: something’s playing",
            line: "Sense and Sensibility starts again once playback leaves room.",
            last: lastTenet,
            actions: queue,
          };
        return {
          icon: "busy",
          tone: "busy",
          state: "Working on Sense and Sensibility, for Alex",
          pct: 42,
          last: lastTenet,
          actions: queue,
        };
      }
      case "dlclear":
        return { ...done("8:00 PM: cleared Heart of the Beast after 7 days, 4.7 GB") };
      case "guide":
        return {
          ...next(
            night ? "6:00\u00a0AM" : "tomorrow, 6:00\u00a0AM",
            unreadOf(id)
              ? "Last ran 6:00 PM: updated the guide, but 1 failed"
              : "Last ran 6:00 PM: 412 channels, to Dec 1",
          ),
          ...(unreadOf(id) && { icon: "alert", tone: "problem", unread: unreadOf(id) }),
          actions: `<button type="button" class="btn quiet small" data-tk-guide aria-label="Live TV guide: update now">Update now</button>`,
        };
    }
  }
  const backupBtn = () =>
    `<button type="button" class="btn quiet small" data-tk-backup aria-label="Backups: back up now">Back up now</button>`;

  // A thin bar under what it's doing, with the count in muted text: "979 of 7,162 videos · 6,183 to go, about 46 nights".
  function progressOf(p) {
    const left = p.total - p.done;
    const eta =
      p.eta === false || !left
        ? ""
        : TK.asked
          ? ""
          : TK.scene === "notranscoder"
            ? ""
            : `, about ${plural(nights(), "night")}`;
    return `<progress class="scan-bar" max="${p.total}" value="${p.done}" aria-label="${esc(p.label || `${num(p.done)} of ${num(p.total)} ${p.unit}`)}"></progress>${
      p.count === false
        ? ""
        : `<p class="wl-count"><span><b>${num(p.done)}</b> of ${num(p.total)} ${p.unit}</span>${left ? `<span>${num(left)} to go${eta}</span>` : ""}</p>`
    }`;
  }

  // Which group a row sits in: working, needing a look, waiting for a time, up to date, or paused.
  function groupOf(s, fails, trying) {
    if (s.tone === "busy") return "working";
    if (s.tone === "paused") return "paused";
    // Failures to look at, or being tried again, need attention whatever else it waits for.
    if (s.tone === "problem" || trying.length || fails.length || s.unread) return "attention";
    if (s.tone === "waiting") return s.icon === "clock" ? "scheduled" : "working";
    return /^Next/.test(s.state) ? "scheduled" : "done";
  }
  const GROUPS = [
    ["working", "Working"],
    ["attention", "Needs attention"],
    ["scheduled", "Scheduled"],
    ["done", "Up to date"],
    ["paused", "Paused"],
  ];

  // A row: the kind with its state's icon | what it's doing now, with a thin bar
  // when there's a count | its last run, muted | its actions at the right, or
  // under the rest with more than two.
  // Failures sit under it, across the last three columns.
  function row(id, name, s) {
    const fails = s.fails || [];
    // What it counts: seek previews are made for videos.
    const unit = id === "previews" ? "video" : "file";
    // While failures are tried again, the line says which it's on and how far,
    // until each is made or fails again (the server keeps them marked till then).
    const trying = fails.filter((f) => f.id in TK.retrying);
    const tryingOn = trying.find((f) => TK.retrying[f.id] !== "line") || trying[0];
    const failLine = trying.length
      ? `<div class="wl-fail is-trying">${svg("busy", "spin")}<p>Trying ${trying.length === 1 ? "it" : plural(trying.length, unit)} again<span>${esc(tryingOn.subject)}: ${TK.retrying[tryingOn.id] === "line" ? "next in line" : pct(TK.retrying[tryingOn.id])}</span></p>
        <button type="button" class="btn quiet small" data-tk-history="${id}" data-tk-failed aria-label="${esc(name)}: see which failed">See which</button></div>`
      : fails.length
        ? `<div class="wl-fail">${svg("alert")}<p>${plural(fails.length, unit)} couldn’t be ${id === "previews" ? "made" : "read"}</p>
        <button type="button" class="btn quiet small" data-tk-retry-all="${id}" aria-label="${esc(name)}: try the failures again">Try ${fails.length === 1 ? "it" : "them"} again</button>
        <button type="button" class="btn quiet small" data-tk-history="${id}" data-tk-failed aria-label="${esc(name)}: see which failed">See which</button>
        ${fails.every((f) => TK.untried[f.id]) ? `<p class="wl-why">${untriedWords(fails)}</p>` : ""}</div>`
        : s.unread
          ? `<div class="wl-fail">${svg("alert")}<p>${esc(s.unread)}</p>
        <button type="button" class="btn quiet small" data-tk-history="${id}" data-tk-failed aria-label="${esc(name)}: see which failed">See which</button></div>`
          : "";
    const stateWords =
      fails.length && s.state === "Up to date" ? `Up to date, but for ${plural(fails.length, unit)}` : s.state;
    const history =
      id === "mv"
        ? ""
        : id === "previews" && !fresh()
          ? `<button type="button" class="btn quiet small" data-tk-history="previews" aria-label="Seek previews: see the last 7 nights">See the last 7 nights</button>`
          : historyBtn(id);
    return {
      group: groupOf(s, fails, trying),
      html: `<li class="wl-row is-${s.tone}" aria-labelledby="wl-${id}">
        <p class="wl-who">${svg(s.icon, s.icon === "busy" ? "spin" : "")}<span id="wl-${id}" tabindex="-1">${esc(name)}</span></p>
        <div class="wl-now"><p class="wl-state"${s.title ? ` title="${esc(s.title)}"` : ""}>${esc(stateWords)}${s.pct != null ? ` <span class="wl-pct">· ${pct(s.pct)}</span>` : ""}</p>${
          s.line ? `<p class="wl-line">${esc(s.line)}</p>` : ""
        }${s.progress ? progressOf(s.progress) : ""}</div>
        <p class="wl-last">${s.last ? esc(s.last) : ""}</p>
        <div class="wl-acts">${s.actions || ""}${history}</div>
        ${failLine}</li>`,
    };
  }

  // A move from Plex runs as its own kind while it's under way (moving-in.js); it's stopped where it's run.
  function movingRow() {
    const m = window.boshMovingIn?.task();
    if (!m) return null;
    return row("mv", "Moving in from Plex", {
      icon: "busy",
      tone: "busy",
      state: m.subject.replace(/, step /, ": step "),
      progress: {
        done: m.count[0] + 0.5,
        total: m.count[1],
        count: false,
        label: `Moving in: step ${m.count[0] + 1} of ${m.count[1]}`,
      },
      actions: `<a class="btn quiet small" href="${m.link}" aria-label="Moving in from Plex: open">Open</a>`,
    });
  }

  /* Seek previews over the last 7 nights: a row a night, the quiet hours
     behind it, when previews were made and when something played over it,
     and how many were made as a bar at the right. */
  const NIGHTS = [
    { day: "Wed", n: 128, play: [[-1.5, -0.6]] },
    { day: "Thu", n: 141, play: [] },
    {
      day: "Fri",
      n: 96,
      play: [[0.83, 2.0]],
    },
    { day: "Sat", n: 139, play: [[3.33, 3.66]] },
    { day: "Sun", n: 152, play: [] },
    { day: "Mon", n: 153, play: [] },
    { day: "Last night", n: 132, play: [[1.17, 1.33]] },
  ];
  function workSpans(len, play) {
    let spans = [[0, len]];
    play.forEach(([a, b]) => {
      spans = spans.flatMap(([s, e]) =>
        b + 1 / 60 <= s || a >= e
          ? [[s, e]]
          : [
              [s, a],
              [b + 1 / 60, e],
            ].filter(([x, y]) => y - x > 0.01),
      );
    });
    return spans;
  }
  function nightsData() {
    const len = quietLen();
    return NIGHTS.map((n, i) => {
      const last = i === NIGHTS.length - 1;
      const none = TK.scene === "notranscoder" && last;
      return { ...n, n: none ? 0 : n.n, work: none ? [] : workSpans(len, n.play) };
    });
  }
  function nightsChart() {
    if (fresh()) return "";
    const len = quietLen(),
      from = hourOf(quiet().from),
      a = -2,
      b = len + 1,
      span = b - a;
    const x = (h) => (((h - a) / span) * 100).toFixed(2);
    const data = nightsData();
    const max = Math.max(...data.map((d) => d.n));
    const avg = Math.round(data.reduce((t, d) => t + d.n, 0) / data.length);
    const low = data.reduce((m, d) => (d.n < m.n ? d : m), data[0]);
    const gave = low.play.find(([p]) => p >= 0);
    const line = !low.n
      ? `<b>None</b> last night: the transcoder was missing.`
      : gave
        ? `Fewest on <b>${low.day === "Last night" ? "last night" : fullDay[low.day]}</b>, when something played from ${clockAt(from + gave[0])}.`
        : `About <b>${avg}</b> a night.`;
    const rows = data
      .map(
        (d) => `<li class="nt-row">
        <span class="nt-day">${esc(d.day)}</span>
        <svg class="nt-strip" viewBox="0 0 100 14" preserveAspectRatio="none" aria-hidden="true">
          <rect class="nt-quiet" x="${x(0)}" y="0" width="${(x(len) - x(0)).toFixed(2)}" height="14"/>
          ${d.play.map(([p, q]) => `<rect class="nt-play" x="${x(Math.max(a, p))}" y="1" width="${(x(Math.min(b, q)) - x(Math.max(a, p))).toFixed(2)}" height="3"/>`).join("")}
          ${d.work.map(([p, q]) => `<rect class="nt-work" x="${x(p)}" y="6" width="${(x(q) - x(p)).toFixed(2)}" height="7"/>`).join("")}
        </svg>
        <span class="nt-made"><span class="nt-bar" style="--r:${max ? (d.n / max).toFixed(3) : 0}"></span><b>${d.n}</b></span>
      </li>`,
      )
      .join("");
    const ticks = [a, 0, len].map((h) => `<span style="left:${x(h)}%">${hourName(from + h)}</span>`).join("");
    return `<div class="chart nt-chart">
      <h3 id="nt-h">The last 7 nights</h3>
      <p class="chart-line">${line}</p>
      <ul class="legend" aria-hidden="true"><li class="key k-quiet">Quiet hours</li><li class="key k-2">Making them</li><li class="key k-3">Something playing</li></ul>
      <ol class="nt" role="img" aria-label="Seek previews made each of the last 7 nights: ${data.map((d) => `${d.day} ${d.n}`).join(", ")}.">${rows}</ol>
      <div class="nt-ticks" aria-hidden="true"><span class="nt-day"></span><span class="nt-axis">${ticks}</span><span class="nt-made-h">Made</span></div>
      <details><summary>Show as a table</summary><div class="tbl-wrap"><table><thead><tr><th scope="col">Night</th><th scope="col">Made</th><th scope="col">Something played</th></tr></thead>
        <tbody>${data.map((d) => `<tr><th scope="row">${esc(d.day)}</th><td>${d.n}</td><td>${d.play.length ? d.play.map(([p, q]) => `${clockAt(from + p)}–${clockAt(from + q)}`).join(", ") : "–"}</td></tr>`).join("")}</tbody></table></div></details>
    </div>`;
  }
  const fullDay = { Wed: "Wednesday", Thu: "Thursday", Fri: "Friday", Sat: "Saturday", Sun: "Sunday", Mon: "Monday" };
  const clockAt = (h) => {
    h = ((h % 24) + 24) % 24;
    const H = Math.floor(h),
      m = Math.round((h - H) * 60);
    return `${H % 12 || 12}:${String(m).padStart(2, "0")} ${H < 12 ? "AM" : "PM"}`;
  };

  /* The last 24 hours, in half hours: people watching against background
     work being busy, quiet hours behind both. */
  const WATCH = [1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1, 0, 1, 2, 2, 3, 4, 5, 5, 3, 2];
  function dayData() {
    const end = nightScene() ? 3 + 40 / 60 : 20 + 42 / 60;
    const qf = hourOf(quiet().from),
      len = quietLen();
    const slots = [],
      start = Math.ceil((end - 24) * 2) / 2;
    for (let i = 0; i < 48; i++) {
      const t0 = start + i * 0.5,
        h = ((t0 % 24) + 24) % 24,
        mid = h + 0.25;
      let watch = fresh() ? 0 : WATCH[Math.floor(h)];
      // Last night, someone watched for 10 minutes at 4:10 AM; tonight in "yield", from 3:20 AM.
      if (!fresh() && !nightScene() && h >= 4 && h < 4.5) watch = 1;
      if (TK.scene === "yield" && t0 >= 3 && t0 < end) watch = 1;
      const inQuiet = (((mid - qf) % 24) + 24) % 24 < len;
      let work = 0;
      if (!fresh()) {
        if (inQuiet && TK.scene !== "notranscoder" && !(TK.scene === "idle" && mid > 5.2)) work = watch ? 0.6 : 1;
        if (TK.scene === "yield" && t0 >= 3.25 && t0 < end) work = 0;
        // Outside quiet hours, only the short bursts that new files and the guide bring.
        if (!inQuiet) work = [20.5, 18, 6].includes(h) ? 0.3 : 0;
        if (h === 3) work = Math.max(work, 0.3);
      }
      if (t0 + 0.5 > end) {
        const part = (end - t0) / 0.5;
        work = Math.min(work, part);
      }
      slots.push({ t0, h, watch, work, inQuiet });
    }
    return { end, slots };
  }
  function dayStrip() {
    const { end, slots } = dayData();
    const x = (i) => ((i / 48) * 100).toFixed(2);
    // Quiet hours as bands: last night's, and tonight's once they've begun.
    const band = slots
      .map((s, i) => (s.inQuiet && !slots[i - 1]?.inQuiet ? i : -1))
      .filter((i) => i >= 0)
      .map((i) => {
        let j = i;
        while (slots[j + 1]?.inQuiet) j++;
        return `<rect class="nt-quiet" x="${x(i)}" y="0" width="${(x(j + 1) - x(i)).toFixed(2)}" height="60"/>`;
      })
      .join("");
    const cols = slots
      .map((s, i) =>
        s.watch
          ? `<rect class="ds-watch" x="${(+x(i) + 0.25).toFixed(2)}" y="${(26 - (s.watch / 5) * 24).toFixed(2)}" width="${(100 / 48 - 0.5).toFixed(2)}" height="${((s.watch / 5) * 24).toFixed(2)}"/>`
          : "",
      )
      .join("");
    const work = slots
      .map((s, i) =>
        s.work
          ? `<rect class="ds-work" x="${x(i)}" y="34" width="${((100 / 48) * s.work).toFixed(2)}" height="24"/>`
          : "",
      )
      .join("");
    const ticks = [0, 12, 24, 36]
      .map((i) => `<span style="left:${x(i)}%">${hourName(Math.round(slots[i].h))}</span>`)
      .join("");
    const gaveWay = slots.filter((s) => s.inQuiet && s.watch && !fresh()).length;
    const busyQuiet = slots.filter((s) => s.inQuiet && s.work >= 1).length * 30;
    const dur = `${Math.floor(busyQuiet / 60)} h${busyQuiet % 60 ? ` ${busyQuiet % 60} min` : ""}`;
    const line = fresh()
      ? "Nothing yet."
      : TK.scene === "notranscoder"
        ? "Seek previews couldn’t run in last night’s quiet hours."
        : TK.scene === "yield"
          ? `Background work has given way since <b>3:20 AM</b>, while something plays.`
          : gaveWay
            ? `Busy for <b>${dur}</b> of last night’s quiet hours, giving way while something played at <b>4:10 AM</b>.`
            : `Busy for <b>${dur}</b> of quiet hours, with nothing playing.`;
    return `<section class="tasks-sec ds" aria-labelledby="ds-h">
      <h2 id="ds-h">The last 24 hours</h2>
      <p class="chart-line">${line}</p>
      <div class="ds-plot" role="img" aria-label="The last 24 hours, in half hours: people watching against background work. ${esc(line.replace(/<[^>]+>/g, ""))}">
        <span class="ds-lab"><span class="key k-3">Watching</span><span class="key k-2">Background work</span></span>
        <svg viewBox="0 0 100 60" preserveAspectRatio="none" aria-hidden="true">${band}<line class="ds-base" x1="0" x2="100" y1="26" y2="26"/>${cols}${work}<line class="ds-base" x1="0" x2="100" y1="58" y2="58"/></svg>
        <span class="ds-ticks">${ticks}<span style="left:100%">Now</span></span>
      </div>
      <details><summary>Show as a table</summary><div class="tbl-wrap"><table><thead><tr><th scope="col">From</th><th scope="col">Streams at most</th><th scope="col">Background work</th></tr></thead>
        <tbody>${slots.map((s) => `<tr><th scope="row">${clockAt(s.h)}${s.inQuiet ? " (quiet hours)" : ""}</th><td>${s.watch}</td><td>${s.work ? `${Math.round(s.work * 30)} min` : "–"}</td></tr>`).join("")}</tbody></table></div></details>
    </section>`;
  }

  // Coming up: only what's worth knowing, in plain words. Frequent checks
  // (reading files, connections, artwork, folder walks) never show.
  function comingUp() {
    const items = [];
    const prev = isPaused("previews")
      ? "Quiet hours start. Seek previews stay paused."
      : TK.scene === "notranscoder"
        ? "Quiet hours start. Seek previews need the transcoder first."
        : TK.scene === "idle" || fresh()
          ? ""
          : `Quiet hours start: seek previews carry on, ${num(prevLeft())} to go`;
    if (nightScene()) {
      items.push(["6:00 AM", "The Live TV guide updates"]);
      if (!isPaused("previews")) items.push([quiet().to, `Quiet hours end. Seek previews wait until ${quiet().from}.`]);
    } else {
      if (prev) items.push([quiet().from, prev]);
      items.push(["3:00 AM", "The nightly backup"]);
      items.push(["6:00 AM", "The Live TV guide updates"]);
    }
    items.push(["11:20 AM", "Clearing unused pictures"]);
    items.sort((p, q) => hourOf(p[0]) - hourOf(q[0]));
    return `<section class="tasks-sec" aria-labelledby="t-coming"><h2 id="t-coming">Coming up</h2><ul class="coming">${items
      .map(([t, w]) => `<li><time>${t.replace(" ", " ")}</time><span>${esc(w)}</span></li>`)
      .join("")}</ul></section>`;
  }

  /* Past runs: a row per finished job. A night's seek previews fold into one
     row that opens to the videos; checks that found nothing fold into a
     line at each day's end; failures never fold. */
  const RUNS = [
    { id: "h1", kind: "read", at: "2026-11-24T20:31", subject: "TV Shows", sum: "Read 2 new files" },
    { id: "h2", kind: "identify", at: "2026-11-24T20:31", subject: "The X-Files S06E14 and S06E15", sum: "Matched" },
    { id: "h3", kind: "artwork", at: "2026-11-24T20:31", subject: "The X-Files, season 6", sum: "9 pictures" },
    { id: "h4", kind: "scan", at: "2026-11-24T20:30", subject: "TV Shows", sum: "Found 2 new files" },
    { id: "h4b", kind: "watch", at: "2026-11-24T20:35", subject: "", sum: "Counted 3 shows for 2 profiles" },
    { id: "h5", kind: "order", at: "2026-11-24T20:00", subject: "Seek previews", sum: "Put 6,221 videos in order" },
    {
      id: "h5b",
      kind: "dlclear",
      at: "2026-11-24T20:00",
      subject: "Heart of the Beast, for Priya",
      sum: "Cleared after 7 days, 4.7 GB",
    },
    {
      id: "h5c",
      kind: "dlconvert",
      at: "2026-11-24T18:52",
      end: "2026-11-24T19:05",
      subject: "Tenet at 720p, for Alex",
      sum: "3.1 GB, made",
    },
    { id: "h6", kind: "guide", at: "2026-11-24T18:00", subject: "HDHomeRun FLEX 4K", sum: "412 channels, to Dec 1" },
    { id: "h7", kind: "guide", at: "2026-11-24T06:00", subject: "HDHomeRun FLEX 4K", sum: "412 channels, to Nov 30" },
    {
      id: "h8",
      kind: "previews",
      at: "2026-11-24T03:00",
      end: "2026-11-24T07:00",
      subject: "132 videos",
      sum: "Made, giving way once at 4:10 AM",
      items: [
        "The X-Files S06E13 · “Agua Mala”",
        "The X-Files S06E12 · “One Son”",
        "Home Alone (1990)",
        "The X-Files S06E11 · “Two Fathers”",
      ],
    },
    { id: "h8b", kind: "tune", at: "2026-11-24T04:10", subject: "", sum: "Updated the statistics of 46 tables" },
    {
      id: "h9",
      kind: "backup",
      at: "2026-11-24T03:00",
      end: "2026-11-24T03:04",
      subject: "The nightly backup",
      sum: "418 MB, checked",
    },
    { id: "h10", kind: "order", at: "2026-11-23T20:00", subject: "Seek previews", sum: "Put 6,353 videos in order" },
    // It gave way before it was through.
    { id: "h10b", kind: "artwork", at: "2026-11-23T19:40", subject: "", sum: "Fetched 214 pictures · stopped partway" },
    { id: "h11", kind: "guide", at: "2026-11-23T18:00", subject: "HDHomeRun FLEX 4K", sum: "412 channels, to Nov 30" },
    { id: "h12", kind: "identify", at: "2026-11-23T14:13", subject: "Fall 2 (2026)", sum: "Matched" },
    { id: "h13", kind: "read", at: "2026-11-23T14:12", subject: "Movies", sum: "Read 1 new file" },
    { id: "h14", kind: "scan", at: "2026-11-23T14:12", subject: "Movies", sum: "Found 1 new file" },
    {
      id: "h15",
      kind: "previews",
      at: "2026-11-23T03:00",
      end: "2026-11-23T07:00",
      subject: "153 videos",
      sum: "Made",
      items: ["The X-Files S06E10 · “Tithonus”", "The X-Files S06E09 · “S.R. 819”", "Shrek 2 (2004)"],
    },
    {
      id: "h16",
      kind: "backup",
      at: "2026-11-23T03:00",
      end: "2026-11-23T03:04",
      subject: "The nightly backup",
      sum: "417 MB, checked",
    },
  ];
  // Each kind's numbers over the last week, from the job record.
  const STATS = {
    previews: () => [
      ["A night", `about ${PREV.perNight}`],
      ["Each video", "about 1 min 47 s"],
      ["Failed, 7 days", String(failsOf("previews").length || "None")],
    ],
    scan: () => [
      ["New files, 7 days", "38"],
      ["Each scan", "about 4 s"],
      ["Failed, 7 days", "None"],
    ],
    read: () => [
      ["A day", "about 6 files"],
      ["Each file", "under a second"],
      ["Failed, 7 days", String(failsOf("read").length || "None")],
    ],
    identify: () => [
      ["A day", "about 5 titles"],
      ["Each", "about 2 s"],
      ["Failed, 7 days", "None"],
    ],
    artwork: () => [
      ["A day", "about 30 pictures"],
      ["Each", "about 1 s"],
      ["Failed, 7 days", "None"],
    ],
    dlconvert: () => [
      ["A day", "about 4 downloads"],
      ["Each", "about 14 min"],
      ["Failed, 7 days", "None"],
    ],
    dlclear: () => [
      ["Runs a day", "24"],
      ["Freed, 7 days", "11.3 GB"],
      ["Failed, 7 days", "None"],
    ],
    order: () => [
      ["Runs a day", "24"],
      ["Each run", "about 2 s"],
      ["Failed, 7 days", "None"],
    ],
    backup: () => [
      ["Each", "about 4 min"],
      ["Size", "418 MB"],
      ["Failed, 30 days", "1"],
    ],
    guide: () => [
      ["Each update", "about 40 s"],
      ["Channels", "412"],
      ["Failed, 7 days", "None"],
    ],
  };
  function historySection() {
    const fails = TK.scene === "failed" ? FAILS : [];
    const rows = fresh()
      ? []
      : [
          ...RUNS.filter((r) => TK.scene !== "notranscoder" || r.kind !== "previews" || r.at < "2026-11-24"),
          ...fails.map((f) => ({ ...f, failed: TK.retried[f.id] !== "made" })),
          ...(TK.scene === "failed" ? UNREAD.map((u) => ({ ...u, failed: true })) : []),
        ].sort((p, q) => (p.at < q.at ? 1 : -1));
    const list = rows.filter((r) => (TK.kind === "all" || r.kind === TK.kind) && (!TK.failedOnly || r.failed));
    const nFails = rows.filter((r) => r.failed && (TK.kind === "all" || r.kind === TK.kind)).length;
    const kindOpts = `<option value="all">All kinds</option>${KINDS.filter((k) => !k.noChoice)
      .map((k) => `<option value="${k.id}"${TK.kind === k.id ? " selected" : ""}>${esc(k.name)}</option>`)
      .join("")}`;
    const filters = `<form class="tk-filters" role="search" aria-label="Filter history" onsubmit="return false">
      <div class="field"><label for="tk-kind">Kind</label><div class="control"><select id="tk-kind">${kindOpts}</select>${svg("down", "chev")}</div></div>
      <fieldset class="seg"><legend class="adm-sr">Show</legend><div class="seg-track">
        <label><input type="radio" name="tk-show" value="all"${TK.failedOnly ? "" : " checked"}><span>Everything</span></label>
        <label><input type="radio" name="tk-show" value="failed"${TK.failedOnly ? " checked" : ""}><span>Failed${nFails ? ` <span class="count">${nFails}</span>` : ""}</span></label>
      </div></fieldset>
    </form>`;
    const stats =
      TK.kind !== "all" && !fresh()
        ? `<dl class="stat-strip tk-stats" aria-label="${esc(kindName(TK.kind))}, the last week">${STATS[TK.kind]()
            .map(([t, v]) => `<div><dt>${t}</dt><dd><span class="num">${esc(v)}</span></dd></div>`)
            .join("")}</dl>${TK.kind === "previews" ? nightsChart() : ""}`
        : "";
    const shown = TK.more ? list : list.slice(0, 13);
    const days = [...new Set(shown.map((r) => r.at.slice(0, 10)))];
    const t = (iso) => clock.format(new Date(iso));
    const row = (r) => {
      // Tried again: in line, then how far, then made (in place, as the failure's
      // own row) or failed again, the same way.
      if (r.why && r.id in TK.retrying) {
        const at = TK.retrying[r.id];
        return `<li class="tk-row is-retrying" id="tk-${r.id}">
          <time datetime="${r.at}">${t(r.at)}</time>
          <span class="tk-what"><strong>${esc(kindName(r.kind))}</strong><span>${esc(r.subject)}</span><small class="path">${esc(r.path)}</small></span>
          <span class="tk-out is-wide" tabindex="-1">${svg("busy", "spin")}<span>${at === "line" ? "Trying again: next in line" : `Trying again · <span class="num">${pct(at)}</span>`}</span></span>
        </li>`;
      }
      if (r.why && !r.failed)
        return `<li class="tk-row" id="tk-${r.id}">
          <time datetime="${r.at}">${t(r.at)}</time>
          <span class="tk-what"><strong>${esc(kindName(r.kind))}</strong><span>${esc(r.subject)}</span></span>
          <span class="tk-out is-wide">${svg("check")}<span>${r.kind === "previews" ? "Made" : "Read"} when tried again, ${t(RETRY_AT)}</span></span>
        </li>`;
      if (r.why && r.failed)
        return `<li class="tk-row is-failed" id="tk-${r.id}">
          <time datetime="${r.at}">${t(r.at)}</time>
          <span class="tk-what"><strong>${esc(kindName(r.kind))}</strong><span>${esc(r.subject)}</span><small class="path">${esc(r.path)}</small></span>
          <span class="tk-out">${svg("alert")}<span>${TK.retried[r.id] === "again" ? `Failed again at ${t(RETRY_AT)}, the same way. ` : ""}${esc(r.why)}${TK.untried[r.id] ? "<small>It can’t be tried now: the folder it’s in is offline.</small>" : ""}</span></span>
          <span class="tk-act"><button type="button" class="btn quiet small" data-tk-retry="${r.id}" aria-label="Try ${esc(r.subject)} again">Try again</button></span>
        </li>`;
      const open = !!TK.open[r.id];
      const all = parseInt(r.subject);
      // The first few, then 50 at a time.
      const names = [...(r.items || [])];
      for (let n = 1; names.length < Math.min(all, (r.items || []).length + (TK.named[r.id] || 0)); n++)
        names.push(
          `Seinfeld S${String(Math.ceil(n / 22)).padStart(2, "0")}E${String(((n - 1) % 22) + 1).padStart(2, "0")}`,
        );
      const left = all - names.length;
      return `<li class="tk-row" id="tk-${r.id}">
          <time datetime="${r.at}">${t(r.at)}${r.end ? `<span>–${t(r.end)}</span>` : ""}</time>
          <span class="tk-what"><strong>${esc(kindName(r.kind))}</strong><span>${esc(r.subject)}</span></span>
          <span class="tk-out${r.items ? "" : " is-wide"}">${svg(r.failed ? "alert" : "check", r.failed ? "tk-caution" : "")}<span>${esc(r.sum)}</span></span>
          ${r.items ? `<span class="tk-act"><button type="button" class="btn quiet small" data-tk-open="${r.id}" aria-expanded="${open}" aria-controls="tk-${r.id}-items">Which${svg("chevdown", "chev")}</button></span>` : ""}
          ${r.items ? `<ul class="tk-items" id="tk-${r.id}-items"${open ? "" : " hidden"}>${names.map((x) => `<li tabindex="-1">${esc(x)}</li>`).join("")}${left ? `<li class="tk-items-more">And ${num(left)} more</li><li><button type="button" class="btn quiet small tk-items-act" data-tk-named="${r.id}">Show more</button></li>` : ""}</ul>` : ""}
        </li>`;
    };
    const body = !rows.length
      ? `<p class="tk-none">Nothing has finished yet. Each job shows here as it ends.</p>`
      : !list.length
        ? `<p class="tk-none">${TK.failedOnly ? "Nothing failed." : "Nothing here yet."}</p>`
        : days
            .map(
              (d) => `<section class="tk-day" aria-labelledby="tkd-${d}"><h3 id="tkd-${d}">${dayName(d)}</h3>
            <ul class="tk-list">${shown
              .filter((r) => r.at.startsWith(d))
              .map(row)
              .join("")}</ul>
            ${TK.failedOnly || (TK.kind !== "all" && TK.kind !== "scan" && TK.kind !== "order") ? "" : `<p class="tk-folded">And ${d === "2026-11-24" ? 118 : 141} checks that found nothing new.</p>`}</section>`,
            )
            .join("") +
          (list.length > shown.length
            ? `<button type="button" class="btn secondary hist-more" data-tk-more>Show earlier</button>`
            : "");
    return `<section class="tasks-sec tk-hist" aria-labelledby="tk-hist-h" id="tk-history">
      <h2 id="tk-hist-h" tabindex="-1">Past runs</h2>
      ${filters}${stats}<p class="adm-sr" role="status">${plural(list.length, "job")}</p>${body}
    </section>`;
  }

  function tasksPage() {
    // One list, a row per kind, grouped by state: what's working first, then what
    // needs a look, what waits for a time, what's up to date, and what's paused.
    // Within a group, the kinds keep the order work flows in.
    const rows = [movingRow(), ...KINDS.filter((k) => !k.noCard).map((k) => row(k.id, k.name, kindState(k.id)))].filter(
      Boolean,
    );
    const groups = GROUPS.map(([g, title]) => [g, title, rows.filter((r) => r.group === g)]).filter(
      ([, , list]) => list.length,
    );
    return frame(
      "tasks",
      `<h2 class="adm-sr">What the server is doing</h2>
      <div class="wl-wrap"><div class="wl-list">${groups
        .map(
          ([g, title, list]) =>
            `<section class="wl-group" aria-labelledby="wl-g-${g}"><h3 id="wl-g-${g}">${title}</h3><ul class="wl-rows">${list.map((r) => r.html).join("")}</ul></section>`,
        )
        .join("")}</div></div>
      <p class="wl-order">Work goes in one order: what someone opened first, then new files, then what’s likely to be watched next. Playback always comes first.</p>
      <div class="tk-pair">${comingUp()}${dayStrip()}</div>
      ${historySection()}`,
    );
  }

  // For Settings → Libraries' line: how seek previews are going.
  window.boshTasks = {
    // Settings → Playback's space in use follows the scene: nearly full while a download waits for room.
    scene: () => TK.scene,
    summary: () => {
      if (TK.scene === "idle")
        return {
          done: true,
          text:
            PREV.total === 1 ? "Seek previews: the one video has them." : `Seek previews: all ${num(PREV.total)} made.`,
        };
      if (isPaused("previews"))
        return { text: `Seek previews: ${num(prevDone())} of ${num(PREV.total)} made, paused.` };
      if (TK.scene === "notranscoder")
        return { text: `Seek previews: ${num(prevDone())} of ${num(PREV.total)} made. They need the transcoder.` };
      return {
        text: `Seek previews: ${num(prevDone())} of ${num(PREV.total)} made, about ${plural(nights(), "night")} to go.`,
      };
    },
  };

  /* ---------- Dashboard ---------- */

  const RANGES = { "24h": "The last 24 hours", "7d": "The last 7 days", "30d": "The last 30 days" };
  const RANGE_SHORT = { "24h": "24 hours", "7d": "7 days", "30d": "30 days" };
  function labels(range) {
    if (range === "24h")
      return Array.from({ length: 24 }, (_, i) => {
        const h = (NOW.getHours() + 1 + i) % 24;
        return h === 0 ? "12 AM" : h < 12 ? `${h} AM` : h === 12 ? "12 PM" : `${h - 12} PM`;
      });
    const n = range === "7d" ? 7 : 30,
      f = new Intl.DateTimeFormat("en-US", range === "7d" ? { weekday: "short" } : { month: "short", day: "numeric" });
    return Array.from({ length: n }, (_, i) => f.format(new Date(NOW.getTime() - (n - 1 - i) * 86400000)));
  }
  // Evening-heavy watching: low through the night, rising after school and work.
  function evening(range, seed, peak) {
    const L = labels(range);
    if (range === "24h")
      return L.map((_, i) => {
        const h = (NOW.getHours() + 1 + i) % 24;
        const base = h < 7 ? 0.05 : h < 16 ? 0.2 : h < 18 ? 0.45 : h < 23 ? 1 : 0.5;
        return Math.round(peak * base * (0.8 + 0.4 * series(seed, 24, 0.5, 0.5)[i]));
      });
    return series(seed, L.length, peak * 0.7, peak * 0.25).map(Math.round);
  }
  function dashData(range) {
    const L = labels(range),
      mult = range === "24h" ? 1 : range === "7d" ? 9 : 9;
    const direct = evening(range, 3, 3 * (range === "24h" ? 1 : mult)),
      streamed = evening(range, 5, 2 * (range === "24h" ? 1 : mult)),
      video = evening(range, 8, 2 * (range === "24h" ? 1 : mult));
    if (range === "24h") {
      const vi = video.indexOf(Math.max(...video));
      video[vi] = Math.max(video[vi], 4);
    }
    const conv =
      range === "24h"
        ? video.map((v) => Math.min(4, v))
        : series(4, L.length, 2.6, 0.9).map((v) => Math.min(4, Math.round(v)));
    conv[conv.indexOf(Math.max(...conv))] = 4; // the most at once in each hour or day; it reached the limit once
    // What Bosh sent in each hour or day, in GB: at home, and away from home.
    const gbOf = (v) => +(v * (range === "24h" ? 0.15 : 1.6)).toFixed(1);
    const home = evening(range, 2, range === "24h" ? 70 : 60).map(gbOf),
      away = evening(range, 6, range === "24h" ? 24 : 20).map((v) => gbOf(v * 0.3));
    // Bosh wasn't running at first: no columns for the first two hours, or the first day.
    const uncounted = range === "24h" ? 2 : range === "7d" ? 1 : 0;
    for (let i = 0; i < uncounted; i++) home[i] = away[i] = null;
    const memHost = series(11, L.length, 9.6, 0.4, 0.2),
      memBosh = series(5, L.length, 1.35, 0.08, 0.2);
    const cpuHost = range === "24h" ? L.map((_, i) => 10 + direct[i] * 2 + video[i] * 9) : series(12, L.length, 24, 6),
      cpuBosh = cpuHost.map((v, i) => Math.max(1, v * 0.62 - 2 + (i % 3)));
    // Live TV's connections at most, by provider, against each one's limit: Northwind's 2 were full once.
    const iptv = evening(range, 4, 2).map((v) => Math.min(2, v)),
      hdhr = evening(range, 9, 2).map((v) => Math.min(4, v)),
      m3u = L.map((_, i) => (i === L.length - 4 ? 1 : 0));
    iptv[iptv.indexOf(Math.max(...iptv))] = 2;
    return {
      L,
      direct,
      streamed,
      video,
      conv,
      home,
      away,
      uncounted,
      memHost,
      memBosh,
      cpuHost,
      cpuBosh,
      iptv,
      hdhr,
      m3u,
    };
  }

  // A chart: columns (stacked) or a line over an area, one y axis, hover and keys.
  // Drawn at the plot's own width, so its text stays at the type scale
  // whatever the chart's size; drawn again when the window changes.
  const plotCfg = {};
  function plot(id, cfg) {
    plotCfg[id] = cfg;
    const n = cfg.L.length;
    return `<div class="plot" data-plot="${id}" tabindex="0" role="group" aria-label="${esc(cfg.label)}. Use the left and right arrows to read each ${n === 24 ? "hour" : "day"}."><div class="tip" hidden></div></div>`;
  }
  function drawPlots() {
    view.querySelectorAll(".plot").forEach(drawPlot);
  }
  function drawPlot(el) {
    const {
      L,
      stacks,
      line,
      area,
      max,
      limit,
      fmt = (v) => Math.round(v).toLocaleString("en-US"),
    } = plotCfg[el.dataset.plot];
    const w = Math.max(240, el.clientWidth),
      h = w > 700 ? 240 : 190,
      left = 36,
      bottom = 24,
      top = 10,
      iw = w - left - 4,
      ih = h - top - bottom,
      n = L.length;
    el._geo = { w, left, step: iw / n, top, ih, n };
    const step = iw / n,
      bw = Math.min(24, step * 0.62);
    const ticks = niceTicks(max);
    const ymax = ticks[ticks.length - 1];
    const y = (v) => top + ih - (v / ymax) * ih;
    let marks = "";
    if (stacks) {
      for (let i = 0; i < n; i++) {
        let acc = 0;
        const x = left + i * step + (step - bw) / 2;
        const segs = stacks.filter((s) => s.values[i] > 0);
        segs.forEach((s, j) => {
          const v = s.values[i],
            y1 = y(acc + v),
            y0 = y(acc),
            gap = j ? 2 : 0;
          const hh = Math.max(0, y0 - y1 - gap),
            last = j === segs.length - 1;
          marks += last
            ? `<path class="${s.cls}" d="${roundTop(x, y1, bw, hh)}"/>`
            : `<rect class="${s.cls}" x="${x.toFixed(1)}" y="${y1.toFixed(1)}" width="${bw.toFixed(1)}" height="${hh.toFixed(1)}"/>`;
          acc += v;
        });
      }
    }
    if (area)
      marks += `<path class="a1" d="M${left + step / 2} ${y(0)} ${area.map((v, i) => `L${(left + i * step + step / 2).toFixed(1)} ${y(v).toFixed(1)}`).join(" ")} L${(left + (n - 1) * step + step / 2).toFixed(1)} ${y(0)}Z"/>`;
    if (line)
      marks += `<path class="l3" d="${line.map((v, i) => `${i ? "L" : "M"}${(left + i * step + step / 2).toFixed(1)} ${y(v).toFixed(1)}`).join(" ")}"/>`;
    const grid = ticks
      .map(
        (t) =>
          `<line class="grid" x1="${left}" x2="${w - 4}" y1="${y(t).toFixed(1)}" y2="${y(t).toFixed(1)}"/><text class="tick" x="${left - 6}" y="${(y(t) + 3.5).toFixed(1)}" text-anchor="end">${fmt(t)}</text>`,
      )
      .join("");
    const every = n <= 8 ? 1 : n <= 24 ? (w > 520 ? 3 : 6) : w > 520 ? 5 : 7;
    const xt = L.map((l, i) =>
      (i % every === 0 || i === n - 1) && (i === n - 1 || n - 1 - i >= every / 2)
        ? `<text class="tick" x="${(left + i * step + step / 2).toFixed(1)}" y="${h - 6}" text-anchor="middle">${i === n - 1 && n === 24 ? "Now" : l}</text>`
        : "",
    ).join("");
    const lim = limit
      ? `<line class="limit" x1="${left}" x2="${w - 4}" y1="${y(limit.v)}" y2="${y(limit.v)}"/><text class="limit-label" x="${w - 6}" y="${y(limit.v) - 5}" text-anchor="end">${esc(limit.label)}</text>`
      : "";
    el.querySelector("svg")?.remove();
    el.insertAdjacentHTML(
      "afterbegin",
      `<svg viewBox="0 0 ${w} ${h}" width="${w}" height="${h}" aria-hidden="true">${grid}${lim}<g class="marks">${marks}</g><g class="hover"></g>${xt}<rect class="hit" x="${left}" y="0" width="${iw}" height="${h - bottom}"/></svg>`,
    );
  }
  let resizeT;
  addEventListener("resize", () => {
    clearTimeout(resizeT);
    resizeT = setTimeout(() => {
      if (location.hash.startsWith("#activity/dashboard")) drawPlots();
    }, 120);
  });
  const roundTop = (x, y, w, h) => {
    const r = Math.min(4, h, w / 2);
    return `M${x.toFixed(1)} ${(y + h).toFixed(1)}V${(y + r).toFixed(1)}Q${x.toFixed(1)} ${y.toFixed(1)} ${(x + r).toFixed(1)} ${y.toFixed(1)}H${(x + w - r).toFixed(1)}Q${(x + w).toFixed(1)} ${y.toFixed(1)} ${(x + w).toFixed(1)} ${(y + r).toFixed(1)}V${(y + h).toFixed(1)}Z`;
  };
  function niceTicks(max) {
    const raw = Math.max(1, max) / 4,
      mag = 10 ** Math.floor(Math.log10(raw)),
      step = [1, 2, 5, 10].map((m) => m * mag).find((s) => s >= raw);
    return Array.from({ length: Math.ceil(max / step) + 1 }, (_, i) => +(i * step).toFixed(6));
  }
  function table(L, cols) {
    return `<details><summary>Show as a table</summary><div class="tbl-wrap"><table><thead><tr><th scope="col">${L.length === 24 ? "Hour" : "Day"}</th>${cols.map((c) => `<th scope="col">${esc(c.name)}</th>`).join("")}</tr></thead>
      <tbody>${L.map((l, i) => `<tr><th scope="row">${l}</th>${cols.map((c) => `<td>${c.fmt ? c.fmt(c.values[i]) : Math.round(c.values[i])}</td>`).join("")}</tr>`).join("")}</tbody></table></div></details>`;
  }

  let dashSeries = {};
  function dashboardPage() {
    const r = ACT.range,
      d = dashData(r),
      empty = ACT.state === "empty";
    const z = (a) => (empty ? a.map(() => 0) : a);
    const total = d.L.map((_, i) => d.direct[i] + d.streamed[i] + d.video[i]);
    const busiest = total.indexOf(Math.max(...total));
    const unitWord = r === "24h" ? "at once, at most" : "plays";
    const sent = d.L.map((_, i) => +((d.home[i] ?? 0) + (d.away[i] ?? 0)).toFixed(1));
    const peak = sent.indexOf(Math.max(...sent));
    const awayShare = Math.round((d.away.reduce((a, b) => a + (b ?? 0), 0) / sent.reduce((a, b) => a + b, 0)) * 100);
    const gbFmt = (v) => (v == null ? "–" : `${v >= 10 || Number.isInteger(v) ? Math.round(v) : v.toFixed(1)} GB`);
    const avg = (a) => Math.round(a.reduce((x, y) => x + y, 0) / a.length);
    dashSeries = {
      streams: {
        L: d.L,
        unit: r === "24h" ? "sessions" : "plays",
        rows: [
          ["Direct Play", z(d.direct), "k-1"],
          ["Direct Stream or Audio Transcoding", z(d.streamed), "k-2"],
          ["Video Transcoding", z(d.video), "k-3"],
        ],
        kind: "stack",
      },
      conv: { L: d.L, unit: "", rows: [["Converting video", z(d.conv), "k-line3"]], kind: "line" },
      net: {
        L: d.L,
        unit: "GB",
        rows: [
          ["At home", z(d.home), "k-1"],
          ["Away from home", z(d.away), "k-3"],
        ],
        kind: "stack",
      },
      mem: {
        L: d.L,
        unit: "GB",
        rows: [
          ["This computer", z(d.memHost), "k-host"],
          ["Bosh", z(d.memBosh), "k-line3"],
        ],
        kind: "line",
      },
      cpu: {
        L: d.L,
        unit: "%",
        rows: [
          ["This computer", z(d.cpuHost), "k-host"],
          ["Bosh", z(d.cpuBosh), "k-line3"],
        ],
        kind: "line",
      },
      live: {
        L: d.L,
        unit: "connections",
        rows: [
          ["Northwind IPTV", z(d.iptv), "k-1"],
          ["HDHomeRun FLEX 4K", z(d.hdhr), "k-2"],
          ["Backup playlist", z(d.m3u), "k-3"],
        ],
        kind: "stack",
      },
    };
    const liveTotal = d.L.map((_, i) => d.iptv[i] + d.hdhr[i] + d.m3u[i]);
    const none = empty ? '<p class="chart-line">Nothing yet. The charts fill in as people watch.</p>' : "";
    const body = `<div class="dash-head">
        <fieldset class="seg"><legend class="adm-sr">Over</legend><div class="seg-track">${Object.entries(RANGE_SHORT)
          .map(
            ([k, t]) =>
              `<label><input type="radio" name="dash-range" value="${k}"${k === r ? " checked" : ""} aria-label="${RANGES[k]}"><span>${t}</span></label>`,
          )
          .join("")}</div></fieldset>
      </div>
      <div class="dash-grid">
        <section class="chart wide" aria-labelledby="c-streams"><h2 id="c-streams">Sessions, by how they play</h2>
          ${none || `<p class="chart-line">Busiest ${r === "24h" ? `at <b>${d.L[busiest]}</b>: <b>${total[busiest]}</b> sessions ${unitWord}` : `on <b>${d.L[busiest]}</b>: <b>${total[busiest]}</b> plays`}. Ordered by how much the server does for each.</p>`}
          <ul class="legend"><li class="key k-1">As it is</li><li class="key k-2">Direct Stream or Audio Transcoding</li><li class="key k-3">Video Transcoding</li></ul>
          ${plot("streams", {
            L: d.L,
            stacks: [
              { cls: "c1", values: z(d.direct) },
              { cls: "c2", values: z(d.streamed) },
              { cls: "c3", values: z(d.video) },
            ],
            max: Math.max(4, ...total),
            label: `Sessions by how they play, ${RANGES[r].toLowerCase()}`,
          })}
          ${table(d.L, [
            { name: "Direct Play", values: z(d.direct) },
            { name: "Direct Stream or Audio Transcoding", values: z(d.streamed) },
            { name: "Video Transcoding", values: z(d.video) },
          ])}
        </section>
        <section class="chart" aria-labelledby="c-conv"><h2 id="c-conv">The transcoder’s video conversions</h2>
          ${none || `<p class="chart-line">At the limit of 4 ${r === "24h" ? "at" : "on"} <b>${d.L[d.conv.indexOf(4)]}</b>, for <b>${r === "24h" ? "12 minutes" : "2 hours"}</b> in all. <b>91%</b> converted with Intel Quick Sync, the rest on the processor.</p>`}
          ${plot("conv", { L: d.L, line: z(d.conv), max: 5, limit: { v: 4, label: "Limit: 4" }, label: `Video conversions at once, ${RANGES[r].toLowerCase()}, against the limit of 4` })}
          ${table(d.L, [{ name: "Converting video, at most", values: z(d.conv) }])}
        </section>
        <section class="chart" aria-labelledby="c-mem"><h2 id="c-mem">Memory</h2>
          ${none || `<p class="chart-line">Bosh averaged <b>${(d.memBosh.reduce((a, b) => a + b, 0) / d.memBosh.length).toFixed(1)} GB</b>; the whole computer <b>${(d.memHost.reduce((a, b) => a + b, 0) / d.memHost.length).toFixed(1)} GB</b> of 16 GB.</p>`}
          <ul class="legend"><li class="key k-host">This computer</li><li class="key">Bosh</li></ul>
          ${plot("mem", { L: d.L, area: z(d.memHost), line: z(d.memBosh), max: 16, limit: { v: 16, label: "16 GB in all" }, fmt: (v) => v + " GB", label: `Memory in use, this computer and Bosh, ${RANGES[r].toLowerCase()}` })}
          ${table(d.L, [
            { name: "This computer", values: z(d.memHost), fmt: (v) => v.toFixed(1) + " GB" },
            { name: "Bosh", values: z(d.memBosh), fmt: (v) => v.toFixed(1) + " GB" },
          ])}
        </section>
        <section class="chart" aria-labelledby="c-net"><h2 id="c-net">The network</h2>
          ${empty ? '<p class="chart-line">Nothing was sent in this time.</p>' : `<p class="chart-line">Busiest ${r === "24h" ? "at" : "on"} <b>${d.L[peak]}</b>: <b>${gbFmt(sent[peak])}</b> sent. <b>${awayShare}%</b> of everything sent went away from home.</p>`}
          <ul class="legend"><li class="key k-1">At home</li><li class="key k-3">Away from home</li></ul>
          ${plot("net", {
            L: d.L,
            stacks: [
              { cls: "c1", values: z(d.home) },
              { cls: "c3", values: z(d.away) },
            ],
            max: Math.max(1, ...sent),
            fmt: (v) => v + " GB",
            label: `What Bosh sent, at home and away from home, ${RANGES[r].toLowerCase()}`,
          })}
          ${table(d.L, [
            { name: "At home", values: z(d.home), fmt: gbFmt },
            { name: "Away from home", values: z(d.away), fmt: gbFmt },
          ])}
        </section>
        ${sendingNow()}
        <section class="chart wide" aria-labelledby="c-cpu"><h2 id="c-cpu">The processor</h2>
          ${none || `<p class="chart-line">Bosh averaged <b>${avg(d.cpuBosh)}%</b>; the whole computer <b>${avg(d.cpuHost)}%</b>.</p>`}
          <ul class="legend"><li class="key k-host">This computer</li><li class="key">Bosh</li></ul>
          ${plot("cpu", { L: d.L, area: z(d.cpuHost), line: z(d.cpuBosh), max: 100, fmt: (v) => v + "%", label: `Processor use, this computer and Bosh, ${RANGES[r].toLowerCase()}` })}
          ${table(d.L, [
            { name: "This computer", values: z(d.cpuHost), fmt: (v) => Math.round(v) + "%" },
            { name: "Bosh", values: z(d.cpuBosh), fmt: (v) => Math.round(v) + "%" },
          ])}
        </section>
        ${
          window.boshLive && !window.boshLive.S.noProviders
            ? `<section class="chart wide" aria-labelledby="c-live"><h2 id="c-live">Live TV connections, by provider</h2>
          ${none || `<p class="chart-line">Northwind IPTV’s <b>2</b> were all in use ${r === "24h" ? "at" : "on"} <b>${d.L[d.iptv.indexOf(2)]}</b>; the backup playlist stood in once, when a feed failed. No one was turned away.</p>`}
          <ul class="legend"><li class="key k-1">Northwind IPTV, limit 2</li><li class="key k-2">HDHomeRun FLEX 4K, limit 4</li><li class="key k-3">Backup playlist, limit 1</li></ul>
          ${plot("live", {
            L: d.L,
            stacks: [
              { cls: "c1", values: z(d.iptv) },
              { cls: "c2", values: z(d.hdhr) },
              { cls: "c3", values: z(d.m3u) },
            ],
            max: Math.max(4, ...liveTotal),
            label: `Live TV connections in use at most, by provider, ${RANGES[r].toLowerCase()}`,
          })}
          ${table(d.L, [
            { name: "Northwind IPTV", values: z(d.iptv) },
            { name: "HDHomeRun FLEX 4K", values: z(d.hdhr) },
            { name: "Backup playlist", values: z(d.m3u) },
          ])}
        </section>`
            : ""
        }
      </div>
`;
    return frame("dashboard", body);
  }
  // Who Bosh is sending to now (DESIGN.md#sending-now): over the last 10
  // seconds, the busiest first, each with its share of it all.
  const SENDING = [
    { who: "priya", name: "Priya", about: "Living Room Apple TV · Swiftfin 1.3", addr: "192.168.1.40", kbps: 11800 },
    { who: "alex", name: "Alex", about: "Firefox on Windows", addr: "192.168.1.23", kbps: 6200 },
    { who: "grandad", name: "Grandad", about: "Grandad’s iPad · Infuse 8.1", addr: "81.2.69.160", kbps: 4000 },
    { who: null, name: "198.51.100.9", about: "", addr: "198.51.100.9", kbps: 180 },
  ];
  const rate = (k) => (k < 1000 ? `${k} kbps` : `${(k / 1000).toFixed(1)} Mbps`);
  function sendingNow() {
    const rows = ACT.state === "empty" ? [] : SENDING.filter((s) => !s.who || sees(s.who));
    const all = rows.reduce((t, s) => t + s.kbps, 0);
    return `<section class="chart" aria-labelledby="c-sending"><h2 id="c-sending">Sending now</h2>
      ${
        rows.length
          ? `<p class="chart-line">To <b>${rows.length}</b> ${rows.length === 1 ? "client" : "clients"}, <b>${rate(all)}</b>${rows.length === 1 ? "" : " in all"}, over the last 10 seconds.</p>
      <ul class="meters send-meters" aria-label="Sending now">${rows.map((s) => `<li><span class="m-name" title="${esc(s.name)}">${esc(s.name)}</span><span class="m-fig">${rate(s.kbps)}</span><span class="m-sub">${s.about ? `${esc(s.about)} · ` : ""}${s.who ? window.boshPlaces.line(s.addr, { home: "At home" }) : esc(window.boshPlaces.place(s.addr).name)}</span><span class="m-bar" aria-hidden="true"><span style="width:${Math.max(1, (s.kbps / all) * 100)}%"></span></span></li>`).join("")}</ul>`
          : '<p class="chart-line">Bosh isn’t sending anything right now.</p>'
      }
      ${window.boshPlaces.credit(rows.map((r) => r.addr))}
    </section>`;
  }
  function hover(plotEl, i) {
    const key = plotEl.dataset.plot,
      s = dashSeries[key];
    if (!s) return;
    const n = s.L.length;
    i = Math.max(0, Math.min(n - 1, i));
    plotEl.dataset.i = i;
    const svgEl = plotEl.querySelector("svg"),
      g = svgEl.querySelector(".hover");
    const { w, left, step, top, ih } = plotEl._geo,
      cx = left + i * step + step / 2;
    g.innerHTML =
      s.kind === "stack"
        ? `<rect class="col-hover" x="${left + i * step}" y="${top}" width="${step}" height="${ih}"/>`
        : `<line class="cross" x1="${cx}" x2="${cx}" y1="${top}" y2="${top + ih}"/>`;
    const tip = plotEl.querySelector(".tip");
    const fmt = (v) =>
      v == null
        ? "–"
        : s.unit === "%"
          ? Math.round(v) + "%"
          : s.unit === "GB"
            ? `${v >= 10 ? Math.round(v) : v.toFixed(1)} GB`
            : `${Math.round(v)}${s.unit && s.unit !== "sessions" && s.unit !== "plays" ? " " + s.unit : ""}`;
    tip.innerHTML = `<b>${s.L[i] === s.L[n - 1] && n === 24 ? "This hour" : s.L[i]}</b>${s.rows.map(([name, v, k]) => `<div><span class="key ${k === "k-line3" ? "" : k}">${esc(name)}</span><span>${fmt(v[i])}</span></div>`).join("")}${s.kind === "stack" && s.rows.length > 1 && s.rows.some((r) => r[1][i] != null) ? `<div><span>Total</span><span>${fmt(s.rows.reduce((t, r) => t + (r[1][i] ?? 0), 0))}</span></div>` : ""}`;
    tip.hidden = false;
    const box = plotEl.getBoundingClientRect(),
      px = (cx / w) * box.width;
    tip.style.left = Math.min(box.width - tip.offsetWidth, Math.max(0, px - tip.offsetWidth / 2)) + "px";
    tip.style.top = "-8px";
    tip.style.transform = "translateY(-100%)";
    plotEl.setAttribute("aria-description", tip.textContent);
  }
  function unhover(plotEl) {
    plotEl.querySelector(".hover").innerHTML = "";
    plotEl.querySelector(".tip").hidden = true;
  }

  /* ---------- History ---------- */

  const HIST = [
    [
      "2026-11-24T19:58",
      "grandad",
      "Shrek",
      "2001",
      "backdrops/1338530881.webp",
      "library",
      "Grandad’s iPad",
      "Video Transcoding",
      "Watching now",
      "",
    ],
    [
      "2026-11-24T19:31",
      "alex",
      "Tenet",
      "2020",
      "backdrops/1538251548.webp",
      "library",
      "Firefox on Windows",
      "Direct Stream · Audio Transcoding",
      "Watching now",
      "",
    ],
    [
      "2026-11-24T18:40",
      "priya",
      "Slow Horses",
      "S5 E2 · “Incommunicado”",
      "shows/slow-horses/s5e2.jpg",
      "shows",
      "Living Room Apple TV",
      "Video Transcoding",
      "47 min",
      "Finished",
    ],
    [
      "2026-11-24T17:05",
      "kids",
      "Minions & Monsters",
      "2026",
      "backdrops/6779829484.webp",
      "kids-movies",
      "Kitchen TV",
      "Direct Stream",
      "1 h 31 min",
      "Finished",
    ],
    [
      "2026-11-24T15:20",
      "mila",
      "The Super Mario Galaxy Movie",
      "2026",
      "backdrops/1886871755.webp",
      "kids-movies",
      "Mila’s tablet",
      "Direct Play",
      "38 min",
      "Stopped at 41%",
    ],
    [
      "2026-11-24T08:12",
      "jordan",
      "Slow Horses",
      "S1 E1 · “Failure’s Contagious”",
      "shows/slow-horses/s1e1.jpg",
      "shows",
      "Chrome on Mac",
      "Direct Play",
      "22 min",
      "Stopped at 54%",
    ],
    [
      "2026-11-23T22:04",
      "simon",
      "Michael",
      "2026",
      "backdrops/1895068395.webp",
      "library",
      "Living Room Apple TV",
      "Direct Play",
      "2 h 7 min",
      "Finished",
    ],
    [
      "2026-11-23T20:15",
      "priya",
      "Slow Horses",
      "S5 E1 · “Bad Dates”",
      "shows/slow-horses/s5e1.jpg",
      "shows",
      "Living Room Apple TV",
      "Video Transcoding",
      "45 min",
      "Finished",
    ],
    [
      "2026-11-23T18:30",
      "kids",
      "Shrek",
      "2001",
      "backdrops/1338530881.webp",
      "kids-movies",
      "Kitchen TV",
      "Direct Stream",
      "1 h 30 min",
      "Finished",
    ],
    [
      "2026-11-23T16:02",
      "robin",
      "Home Alone 2: Lost In New York",
      "1992",
      "backdrops/581019360.webp",
      "library",
      "Robin’s phone",
      "Video Transcoding",
      "1 h 2 min",
      "Stopped at 52%",
    ],
    [
      "2026-11-22T21:10",
      "grandad",
      "The Hunger Games",
      "2012",
      "backdrops/521035514.webp",
      "library",
      "Grandad’s iPad",
      "Video Transcoding",
      "2 h 22 min",
      "Finished",
    ],
  ];
  const libName = { library: "Movies", shows: "Shows", "kids-movies": "Kids Movies" };
  const dayName = (d) =>
    d === "2026-11-24"
      ? "Today"
      : d === "2026-11-23"
        ? "Yesterday"
        : new Intl.DateTimeFormat("en-US", { weekday: "long", month: "long", day: "numeric" }).format(
            new Date(d + "T12:00"),
          );
  function historyPage() {
    const all = ACT.state === "empty" ? [] : HIST.filter((h) => sees(h[1]));
    const f = ACT.filters;
    const opts = (name, id, values, label) =>
      `<div class="field"><label for="${id}">${label}</label><div class="control"><select id="${id}" data-hist-filter="${name}"><option value="all">All</option>${values.map(([v, t]) => `<option value="${esc(v)}"${f[name] === v ? " selected" : ""}>${esc(t)}</option>`).join("")}</select>${svg("down", "chev")}</div></div>`;
    const profiles = [...new Set(all.map((h) => h[1]))].map((id) => [id, nameOf(id)]);
    const libs = [...new Set(all.map((h) => h[5]))].map((id) => [id, libName[id]]);
    const devs = [...new Set(all.map((h) => h[6]))].map((d) => [d, d]);
    const list = all.filter(
      (h) =>
        (f.profile === "all" || h[1] === f.profile) &&
        (f.library === "all" || h[5] === f.library) &&
        (f.device === "all" || h[6] === f.device),
    );
    const filtering = f.profile !== "all" || f.library !== "all" || f.device !== "all";
    if (!all.length)
      return frame(
        "history",
        empty(
          "history",
          "No plays yet",
          "Every play shows here: who watched what, on which device, for how long and how it played.",
        ),
      );
    const shown = ACT.histMore ? list : list.slice(0, 9);
    const days = [...new Set(shown.map((h) => h[0].slice(0, 10)))];
    const filters = `<form class="hist-filters" role="search" aria-label="Filter plays" onsubmit="return false">${opts("profile", "hf-profile", profiles, "Profile")}${opts("library", "hf-library", libs, "Library")}${opts("device", "hf-device", devs, "Device")}${filtering ? '<button type="button" class="btn quiet" data-hist-clear>Clear filters</button>' : ""}</form>`;
    const body = list.length
      ? days
          .map(
            (day) =>
              `<section class="hist-day" aria-labelledby="hd-${day}"><h2 id="hd-${day}">${dayName(day)}</h2><ul class="hist-list">${shown
                .filter((h) => h[0].startsWith(day))
                .map(
                  (h) => `<li class="hist">
        <time datetime="${h[0]}">${clock.format(new Date(h[0]))}</time>
        <img class="hist-thumb" src="${h[4]}" alt="" loading="lazy" onerror="this.removeAttribute('src')">
        <span class="hist-what"><strong>${esc(h[2])}</strong><small>${esc(h[3])} · ${libName[h[5]]}</small></span>
        <span class="hist-who">${avatar(h[1])}<span>${esc(nameOf(h[1]))}</span></span>
        <span class="hist-dev">${esc(h[6])}<small>${esc(h[7])}</small></span>
        <span class="hist-len">${esc(h[8])}${h[9] ? `<small>${esc(h[9])}</small>` : ""}</span></li>`,
                )
                .join("")}</ul></section>`,
          )
          .join("") +
        (list.length > shown.length
          ? `<button type="button" class="btn secondary hist-more" data-hist-more>Show earlier plays</button>`
          : "")
      : empty(
          "search",
          "No plays match",
          "Nothing was played with these filters. Try fewer of them.",
          '<button type="button" data-hist-clear>Clear filters</button>',
        );
    const kept = A.historyKept?.() || "1 year";
    const keptLine = `<p class="hist-kept">${kept === "Forever" ? "Plays are kept for good." : `Plays are kept for ${kept === "1 year" ? "a year" : kept}.`} <a href="#settings/server">Change in Settings → Server</a></p>`;
    return frame(
      "history",
      filters + `<p class="adm-sr" role="status">${plural(list.length, "play")}</p>` + body + keptLine,
    );
  }

  /* ---------- Downloads: the queue ---------- */
  // GET /api/v1/activity/downloads (playback.md → Converted downloads): every
  // download still on the server, oldest asked first, for the profiles
  // Activity shows the viewer. Each: when it was asked, what, who, which
  // device, and where it is. Watched, not changed: no actions.
  // [asked, profile, title, line, still, device, its icon, state, how far,
  // more, when the device last opened Bosh]
  const DLQ = [
    [
      "2026-11-17T19:40",
      "priya",
      "Heart of the Beast",
      "2026 · 1080p · 4.7 GB",
      "backdrops/6808370288.webp",
      "iPad · Bosh app",
      "tablet",
      "waiting",
      null,
      "cleared",
    ],
    [
      "2026-11-24T18:12",
      "alex",
      "Tenet",
      "2020 · 720p · 3.1 GB",
      "backdrops/1538251548.webp",
      "iPhone · Bosh app",
      "phone",
      "ready",
      null,
      "7:05 PM",
      "2 hours ago",
    ],
    [
      "2026-11-24T18:12",
      "alex",
      "Slow Horses",
      "S5 E1 · Bad Dates · 720p · 1.0 GB",
      "shows/slow-horses/s5e1.jpg",
      "iPhone · Bosh app",
      "phone",
      "collecting",
      35,
      null,
      "2 hours ago",
    ],
    [
      "2026-11-24T19:20",
      "alex",
      "Sense and Sensibility",
      "2026 · 1080p · 5.2 GB",
      "backdrops/6825120884.webp",
      "iPad · Bosh app",
      "tablet",
      "converting",
      42,
      "about 12 min",
    ],
    [
      "2026-11-24T19:20",
      "alex",
      "Slow Horses",
      "S5 E2 · Incommunicado · 1080p · 2.2 GB",
      "shows/slow-horses/s5e2.jpg",
      "iPad · Bosh app",
      "tablet",
      "queued",
    ],
    [
      "2026-11-24T19:55",
      "simon",
      "The Odyssey",
      "2026 · 1080p · 6.9 GB",
      "backdrops/6821732138.webp",
      "Study computer · Chrome",
      "laptop",
      "queued",
    ],
    [
      "2026-11-24T20:30",
      "jordan",
      "Verity",
      "2026 · 720p · 2.4 GB",
      "backdrops/6808034868.webp",
      "Pixel · Chrome",
      "phone",
      "queued",
    ],
  ];
  // ?twins=1: Alex's old iPhone, with the same name as the new one and not
  // yet renamed, has a download waiting too.
  if (new URLSearchParams(location.search).get("twins") === "1")
    DLQ.splice(3, 0, [
      "2026-11-24T18:30",
      "alex",
      "Toy Story 5",
      "2026 · 720p · 2.4 GB",
      "backdrops/6791110621.webp",
      "iPhone · Bosh app",
      "phone",
      "ready",
      null,
      "6:40 PM",
      "3 weeks ago",
    ]);
  // Two of a person's devices with one name are told apart by when each
  // last opened Bosh, until one is renamed.
  const devName = (d) =>
    DLQ.some((o) => o[1] === d[1] && o[5] === d[5] && o[10] !== d[10]) ? `${d[5]} (opened ${d[10]})` : d[5];
  // The queue follows Tasks' scene: nothing converts when nothing runs (idle:
  // only what waits for devices is left), and the one at the head waits for
  // room, the transcoder, or playback to finish.
  const HELD = { dlroom: "room", notranscoder: "transcoder", yield: "playback" };
  const dlQueue = () =>
    ACT.state === "empty"
      ? []
      : DLQ.filter((d) => sees(d[1]))
          .filter((d) => TK.scene !== "idle" || !["converting", "queued"].includes(d[7]))
          .map((d) =>
            HELD[TK.scene] && d[7] === "converting" ? [...d.slice(0, 7), "queued", null, HELD[TK.scene], d[10]] : d,
          );
  // Where it is, in a word or two, then the line under it when it adds something.
  function dlState(d) {
    const [, , , , , , , state, at, more] = d;
    // The device's column beside it tells two of one name apart.
    const short = d[5].split(" · ")[0];
    switch (state) {
      case "queued":
        return {
          word: "Queued",
          line: {
            room: "Waiting for room",
            transcoder: "Waiting for the transcoder",
            playback: "Giving way to playback; starts again after it",
          }[more],
          tone: more === "room" || more === "transcoder" ? "is-caution" : "",
        };
      case "converting":
        return { word: `Converting · ${at} %`, bar: at, line: more };
      case "ready":
        return { word: "Ready", line: `Since ${more}, for ${short} to collect` };
      case "collecting":
        return { word: `Downloading · ${at} %`, bar: at, line: `To ${short}` };
      case "waiting":
        return {
          word: `Waiting for ${short}`,
          line: `Its file was cleared after 7 days. Made again when ${short} opens Bosh.`,
        };
    }
  }
  function downloadsPage() {
    const list = dlQueue();
    if (!list.length)
      return frame(
        "downloads",
        empty(
          "download",
          "No downloads waiting",
          "Downloads people ask for show here while the server converts them and until their devices collect them.",
        ),
      );
    const days = [...new Set(list.map((d) => d[0].slice(0, 10)))];
    const { used, budget } = A.downloadsSpace();
    const converting = list.find((d) => d[7] === "converting");
    const strip = `<dl class="stat-strip dq-strip" aria-label="Downloads now">
      <div><dt>In the queue</dt><dd><span class="num">${list.length}</span> ${list.length === 1 ? "download" : "downloads"}<small>${plural(new Set(list.map((d) => d[1])).size, "person", "people")}</small></dd></div>
      <div><dt>Converting</dt><dd>${converting ? `<span class="num">${converting[8]}</span> %<small>${esc(converting[2])}, for ${esc(nameOf(converting[1]))}</small>` : "None"}</dd></div>
      <div><dt>Space for downloads</dt><dd><span class="num">${used}</span> GB<small>of ${budget}</small></dd></div>
    </dl>`;
    const body = days
      .map(
        (day) =>
          `<section class="hist-day" aria-labelledby="dq-${day}"><h2 id="dq-${day}">${dayName(day)}</h2><ul class="hist-list">${list
            .filter((d) => d[0].startsWith(day))
            .map((d) => {
              const st = dlState(d);
              return `<li class="hist dq">
        <time datetime="${d[0]}">${clock.format(new Date(d[0]))}</time>
        <img class="hist-thumb" src="${d[4]}" alt="" loading="lazy" onerror="this.removeAttribute('src')">
        <span class="hist-what"><strong>${esc(d[2])}</strong><small>${esc(d[3])}</small></span>
        <span class="hist-who">${avatar(d[1])}<span>${esc(nameOf(d[1]))}</span></span>
        <span class="hist-dev dq-dev">${svg(d[6])}<span>${esc(devName(d))}</span></span>
        <span class="dq-state ${st.tone || ""}"><b>${esc(st.word)}</b>${st.bar != null ? `<progress class="dl-bar" max="100" value="${st.bar}" aria-label="${esc(st.word)}"></progress>` : ""}${st.line ? `<small>${esc(st.line)}</small>` : ""}</span></li>`;
            })
            .join("")}</ul></section>`,
      )
      .join("");
    const foot = `<p class="hist-kept">Ready downloads no device collects are cleared after 7 days, or sooner when the space for downloads is full. <a href="#settings/playback">Change the space in Settings → Playback</a></p>`;
    return frame(
      "downloads",
      strip + `<p class="adm-sr" role="status">${plural(list.length, "download")}</p>` + body + foot,
    );
  }

  // Redraws Tasks in place, keeping the scroll, and puts focus back.
  function redrawTasks(focus) {
    if (!location.hash.startsWith("#activity/tasks")) return;
    render(["activity", "tasks"]);
    if (focus) view.querySelector(focus)?.focus();
  }
  // Trying failures again, one at a time: each waits in line (it goes ahead of
  // the backlog, as an opened title does), then shows how far it's got, then
  // what came of it. Only one comes right here (it had finished copying since);
  // the others fail the same way again.
  function tryAgain(list, focus) {
    // Nothing is tried, and it says why; focus stays on the button.
    if (TK.offline) {
      const one = document.activeElement.closest("[data-tk-retry]");
      list.forEach((f) => (TK.untried[f.id] = true));
      redrawTasks(one ? focus : `[data-tk-retry-all="${list[0].kind}"]`);
      A.say(one ? "It can’t be tried now: the folder it’s in is offline." : untriedWords(list));
      return;
    }
    list.forEach((f) => {
      delete TK.retried[f.id];
      TK.retrying[f.id] = "line";
    });
    redrawTasks(focus);
    const step = (i) => {
      const f = list[i];
      if (!f) {
        const made = list.filter((x) => TK.retried[x.id] === "made"),
          again = list.length - made.length;
        const what = (x) => (x.kind === "previews" ? "seek previews made" : "read");
        A.say(
          list.length === 1
            ? `${list[0].subject}: ${made.length ? what(list[0]) : "failed again, the same way"}.`
            : made.length
              ? `${made.map((x) => x.subject).join(", ")} worked.${again ? ` ${plural(again, "other")} failed again, the same way.` : ""}`
              : "They failed again, the same way.",
        );
        return;
      }
      [0, 38, 81].forEach((n, k) =>
        A.later(
          () => {
            TK.retrying[f.id] = n;
            redrawTasks(focus);
          },
          500 * (k + 1),
        ),
      );
      A.later(() => {
        delete TK.retrying[f.id];
        TK.retried[f.id] = f.works ? "made" : "again";
        redrawTasks(focus);
        step(i + 1);
      }, 2000);
    };
    A.later(() => step(0), 600);
  }
  function tasksClick(t) {
    const pause = t.closest("[data-tk-pause]");
    if (pause) {
      const id = pause.dataset.tkPause,
        name = kindName(id);
      if (isPaused(id)) {
        delete TK.paused[id];
        if (id === "previews" && TK.scene === "paused") setScene("evening");
        A.say(`${name} resumed.`);
      } else {
        TK.paused[id] =
          `By ${viewerIsOwner() ? "Simon" : "Jordan"}, just now. Nothing more is done until it’s resumed.`;
        if (id === "previews") TK.asked = false;
        A.say(`${name} paused. The rest goes on.`);
      }
      redrawTasks(`[data-tk-pause="${id}"]`);
      return true;
    }
    if (t.closest("[data-tk-now]")) {
      TK.asked = true;
      redrawTasks("[data-tk-quiet]");
      A.say("Making seek previews now. It still gives way when something plays.");
      return true;
    }
    if (t.closest("[data-tk-quiet]")) {
      TK.asked = false;
      redrawTasks("[data-tk-now]");
      A.say(`Back to quiet hours. Seek previews resume at ${quiet().from}.`);
      return true;
    }
    const hist = t.closest("[data-tk-history]");
    if (hist) {
      TK.kind = hist.dataset.tkHistory;
      TK.failedOnly = "tkFailed" in hist.dataset;
      TK.more = false;
      redrawTasks();
      const h = view.querySelector("#tk-hist-h");
      h.scrollIntoView({
        block: "start",
        behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth",
      });
      h.focus({ preventScroll: true });
      return true;
    }
    const retry = t.closest("[data-tk-retry]");
    if (retry) {
      const id = retry.dataset.tkRetry;
      // The row says how it's going in place of its button; focus stays on the row.
      tryAgain([FAILS.find((x) => x.id === id)], `#tk-${id} .tk-out[tabindex], [data-tk-retry="${id}"]`);
      return true;
    }
    const all = t.closest("[data-tk-retry-all]");
    if (all) {
      const id = all.dataset.tkRetryAll;
      tryAgain(failsOf(id), `[data-tk-history="${id}"][data-tk-failed]`);
      return true;
    }
    const open = t.closest("[data-tk-open]");
    if (open) {
      const id = open.dataset.tkOpen;
      TK.open[id] = !TK.open[id];
      open.setAttribute("aria-expanded", TK.open[id]);
      document.getElementById(`tk-${id}-items`).hidden = !TK.open[id];
      return true;
    }
    const named = t.closest("[data-tk-named]");
    if (named) {
      const id = named.dataset.tkNamed,
        was = document.querySelectorAll(`#tk-${id}-items li[tabindex]`).length;
      TK.named[id] = (TK.named[id] || 0) + 50;
      redrawTasks(`#tk-${id}-items li:nth-child(${was + 1})`);
      return true;
    }
    if (t.closest("[data-tk-more]")) {
      TK.more = true;
      redrawTasks();
      return true;
    }
    const quick = t.closest("[data-tk-backup], [data-tk-guide]");
    if (quick) {
      const backup = "tkBackup" in quick.dataset;
      quick.setAttribute("aria-disabled", "true");
      quick.innerHTML = `${svg("busy", "spin")}${backup ? "Backing up…" : "Updating…"}`;
      A.say(backup ? "Backing up now." : "Updating the Live TV guide now.");
      return true;
    }
    return false;
  }

  /* ---------- Rendering ---------- */

  function revealActivityTab() {
    const tabs = view.querySelector(".act-tabs");
    const current = tabs?.querySelector("[aria-current]");
    if (!current) return;
    const box = tabs.getBoundingClientRect(),
      tab = current.getBoundingClientRect();
    if (tab.right > box.right) tabs.scrollLeft += tab.right - box.right;
    else if (tab.left < box.left) tabs.scrollLeft -= box.left - tab.left;
  }
  window.addEventListener("resize", revealActivityTab);
  function render(parts) {
    view.classList.add("adm");
    const [, sub = ""] = parts;
    if (!mock.admin) {
      view.innerHTML = `<div class="act"><div class="act-head"><div><h1 tabindex="-1">Activity</h1><p class="area-line">Activity is for the server’s administrators. Ask the owner if you need something from it.</p></div></div><a class="btn secondary" href="#home">Go to Home</a></div>`;
      return;
    }
    if (!mock.confirmed) {
      view.innerHTML = A.confirmPanel();
      view.querySelector("#confirm-password")?.focus();
      return;
    }
    view.innerHTML =
      sub === "tasks"
        ? tasksPage()
        : sub === "dashboard"
          ? dashboardPage()
          : sub === "history"
            ? historyPage()
            : sub === "downloads"
              ? downloadsPage()
              : nowPage();
    revealActivityTab();
    if (sub === "dashboard") drawPlots();
    sessions.forEach((s) => {
      delete s.fresh;
    });
    if (ACT.flash && location.hash !== ACT.flashAt) ACT.flash = "";
  }
  // A stop's line is said once: leaving the page it was said on clears it.
  addEventListener("hashchange", () => {
    if (ACT.flash && location.hash !== ACT.flashAt) ACT.flash = "";
  });
  extraPages.activity = { title: () => "Activity", active: "activity", render };

  // Live: the cards' places, what each sends, and the server's numbers move;
  // nothing is redrawn under the pointer or focus.
  setInterval(() => {
    if (!location.hash.startsWith("#activity") || ACT.state !== "live" || !mock.admin || !mock.confirmed) return;
    ACT.tick++;
    sessions.forEach((s) => {
      if (s.state === "playing") s.at = Math.min(s.length, s.at + 2);
      if (s.state === "playing" && s.mode !== "Direct Play")
        s.mbps = Math.max(1, +(s.mbps * (0.96 + Math.random() * 0.08)).toFixed(1));
      const el = document.getElementById(s.id);
      if (!el) return;
      el.querySelector(".sess-progress span").style.width = Math.min(100, (s.at / s.length) * 100) + "%";
      el.querySelector(".sess-progress").setAttribute("aria-valuenow", Math.round(s.at));
      el.querySelector(".sess-progress").setAttribute("aria-valuetext", `${hms(s.at)} of ${hms(s.length)}`);
      const pos = el.querySelector("[data-pos]");
      if (pos) pos.textContent = hms(s.at); // a live channel has no place to count
      const m = el.querySelector("[data-mbps]");
      if (m) m.textContent = mbps(s.mbps);
    });
    const list = visible(),
      sent = view.querySelector('[data-t="sent"]'),
      away = view.querySelector('[data-t="away"]');
    if (sent) sent.textContent = mbps(list.reduce((t, s) => t + s.mbps, 0));
    if (away) away.textContent = mbps(list.filter((s) => !s.home).reduce((t, s) => t + s.mbps, 0));
    if (ACT.tick % 3 === 0) {
      SERVER.cpuHost.push(Math.max(5, SERVER.cpuHost.at(-1) + (Math.random() - 0.5) * 8));
      SERVER.cpuHost.shift();
      SERVER.cpuBosh.push(
        Math.max(2, Math.min(SERVER.cpuHost.at(-1) - 3, SERVER.cpuBosh.at(-1) + (Math.random() - 0.5) * 6)),
      );
      SERVER.cpuBosh.shift();
      const box = view.querySelector("[data-spark-cpu]");
      if (box) {
        box.innerHTML = spark(
          SERVER.cpuHost,
          SERVER.cpuBosh,
          sparkMax(SERVER.cpuHost),
          `Processor over the last hour: this computer ${Math.round(SERVER.cpuHost.at(-1))}% now, Bosh ${Math.round(SERVER.cpuBosh.at(-1))}% now`,
        );
        view.querySelector("[data-cpu-host]").textContent = Math.round(SERVER.cpuHost.at(-1)) + "%";
        view.querySelector("[data-cpu-bosh]").textContent = Math.round(SERVER.cpuBosh.at(-1)) + "%";
      }
    }
  }, 2000);

  /* ---------- Events ---------- */

  document.addEventListener("click", (e) => {
    if (!location.hash.startsWith("#activity")) return;
    const t = e.target;
    const det = t.closest("[data-sess-details]");
    if (det) {
      const id = det.dataset.sessDetails,
        open = !ACT.open[id];
      ACT.open[id] = open;
      det.setAttribute("aria-expanded", open);
      document.getElementById(id + "-d").hidden = !open;
      return;
    }
    const stop = t.closest("[data-sess-stop]");
    if (stop) return stopDialog(stop.dataset.sessStop);
    if (tasksClick(t)) return;
    if (t.closest("[data-hist-clear]")) {
      ACT.filters = { profile: "all", library: "all", device: "all" };
      render(["activity", "history"]);
      view.querySelector("#hf-profile")?.focus();
      return;
    }
    if (t.closest("[data-hist-more]")) {
      ACT.histMore = true;
      render(["activity", "history"]);
      return;
    }
    if (t.closest("[data-act-retry]")) {
      ACT.state = "live";
      group.querySelector("#mock-act-state").value = "live";
      render(location.hash.slice(1).split("/"));
      A.say("Live updates are back.");
    }
  });
  document.addEventListener("change", (e) => {
    const t = e.target;
    if (t.id === "tk-kind" || t.name === "tk-show") {
      if (t.id === "tk-kind") TK.kind = t.value;
      else TK.failedOnly = t.value === "failed";
      TK.more = false;
      redrawTasks(t.id === "tk-kind" ? "#tk-kind" : `[name="tk-show"][value="${t.value}"]`);
      return;
    }
    if (t.name === "dash-range") {
      ACT.range = t.value;
      render(["activity", "dashboard"]);
      view.querySelector(`[name="dash-range"][value="${t.value}"]`)?.focus();
      return;
    }
    if (t.dataset.histFilter) {
      ACT.filters[t.dataset.histFilter] = t.value;
      ACT.histMore = false;
      const id = t.id;
      render(["activity", "history"]);
      view.querySelector("#" + id)?.focus();
    }
  });
  // Charts: the pointer or the arrow keys pick an hour or day; the tip says it.
  view.addEventListener("pointermove", (e) => {
    const p = e.target.closest?.(".plot");
    if (!p) return;
    if (!p._geo) return;
    const r = p.querySelector("svg").getBoundingClientRect(),
      x = ((e.clientX - r.left) / r.width) * p._geo.w;
    hover(p, Math.floor((x - p._geo.left) / p._geo.step));
  });
  view.addEventListener(
    "pointerleave",
    (e) => {
      if (e.target.closest?.(".plot")) unhover(e.target.closest(".plot"));
    },
    true,
  );
  view.addEventListener("keydown", (e) => {
    const p = e.target.closest?.(".plot");
    if (!p || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) return;
    e.preventDefault();
    const n = dashSeries[p.dataset.plot].L.length,
      i = p.dataset.i == null ? n - 1 : +p.dataset.i;
    hover(p, e.key === "Home" ? 0 : e.key === "End" ? n - 1 : i + (e.key === "ArrowLeft" ? -1 : 1));
  });
  view.addEventListener("focusout", (e) => {
    if (e.target.classList?.contains("plot")) unhover(e.target);
  });

  window.boshActivityPlaying = () => (mock.confirmed ? visible().length : 0);

  /* ---------- The mockup's controls ---------- */

  const group = addMock(
    "Activity (administrators)",
    `
    <a href="#activity">Now playing</a>
    <a href="#activity/tasks">Tasks</a>
    <a href="#activity/downloads">Downloads: the queue</a>
    <a href="?tasks=dlroom#activity/tasks">Tasks: a download waits for room</a>
    <a href="?activity=empty#activity/downloads">Downloads: none waiting</a>
    <a href="#activity/dashboard">Dashboard</a>
    <a href="#activity/history">History</a>
    <label>State <select id="mock-act-state"><option value="live">Live</option><option value="empty">A new server: nothing playing, nothing waiting</option><option value="stale">Live updates lost</option></select></label>
    <label>Tasks <select id="mock-tk-scene"><option value="evening">Evening: previews wait for quiet hours</option><option value="quiet">Quiet hours: working through the backlog</option><option value="yield">Quiet hours: giving way to playback</option><option value="paused">Seek previews paused</option><option value="failed">Some failed</option><option value="offline">Some failed, and their folder is offline</option><option value="idle">Nothing running or waiting</option><option value="one">Nothing running or waiting, one video</option><option value="notranscoder">No transcoder</option><option value="dlroom">A download waits for room</option></select></label>
    <label><input type="checkbox" id="mock-act-jordan"> Signed in as Jordan, an administrator, not the owner</label>
    <label><input type="checkbox" id="mock-act-stopfail"> Stopping a session fails</label>
    <button type="button" id="mock-act-new">Someone starts playing</button>`,
  );
  const rerender = () => {
    if (location.hash.startsWith("#activity")) render(location.hash.slice(1).split("/"));
  };
  group.querySelector("#mock-act-state").onchange = (e) => {
    ACT.state = e.target.value;
    rerender();
  };
  function setScene(v) {
    // "one": nothing left to do either, on a server with a single video.
    TK.scene = v === "one" ? "idle" : v === "offline" ? "failed" : v;
    TK.offline = v === "offline";
    TK.untried = {};
    PREV.total = v === "one" ? 1 : VIDEOS;
    TK.asked = false;
    TK.paused = {};
    TK.retried = {};
    TK.retrying = {};
    group.querySelector("#mock-tk-scene").value = v;
  }
  // ?tasks=quiet (or another scene) opens Tasks in that state, for review tools.
  const askedScene = new URLSearchParams(location.search).get("tasks");
  if (askedScene) setScene(askedScene);
  // ?retrying=f1 (with ?tasks=failed) shows those failures being tried again,
  // the first at 38 %, the rest in line; ?retried=f2:made,f1:again shows what came of it.
  for (const [i, id] of (new URLSearchParams(location.search).get("retrying") || "")
    .split(",")
    .filter(Boolean)
    .entries())
    TK.retrying[id] = i ? "line" : 38;
  for (const pair of (new URLSearchParams(location.search).get("retried") || "").split(",").filter(Boolean)) {
    const [id, what] = pair.split(":");
    TK.retried[id] = what;
  }
  // ?kind=previews opens Tasks with Past runs filtered to that kind.
  const askedKind = new URLSearchParams(location.search).get("kind");
  if (askedKind && KINDS.some((k) => k.id === askedKind && !k.noChoice)) TK.kind = askedKind;
  if (new URLSearchParams(location.search).get("activity") === "empty") {
    ACT.state = "empty";
    group.querySelector("#mock-act-state").value = "empty";
  }
  group.querySelector("#mock-tk-scene").onchange = (e) => {
    setScene(e.target.value);
    rerender();
    // Settings → Playback's space in use follows the scene too.
    // Drawn again in place, as a save draws it (the shell's route()).
    if (location.hash.startsWith("#settings/playback")) route();
  };
  group.querySelector("#mock-act-jordan").onchange = (e) => {
    if (window.boshUsers) window.boshUsers.U.owner = !e.target.checked;
    const u = document.getElementById("mock-not-owner");
    if (u) u.checked = e.target.checked;
    rerender();
  };
  group.querySelector("#mock-act-stopfail").onchange = (e) => {
    ACT.stopFails = e.target.checked;
  };
  group.querySelector("#mock-act-new").onclick = () => {
    if (!sessions.some((s) => s.id === ARRIVAL.id)) sessions.unshift({ ...ARRIVAL, fresh: true });
    if (location.hash !== "#activity") location.hash = "#activity";
    else rerender();
  };
})();
