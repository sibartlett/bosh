// Activity, for administrators: Now playing (every session, with the server
// beside it), Tasks (the job queue), the Dashboard (over time) and History.
// Its own area, from the user menu: index.html#activity. Loaded after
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
  });

  /* ---------- Sample data ---------- */

  // The mockup's clock: 8:42 PM on November 24, Live TV's (live.js), so a
  // channel, a recording and a connection read the same on both pages.
  const NOW = new Date("2026-11-24T20:42:00");
  const ACT = {
    state: "live", // live, empty (nothing playing or waiting: a new server), stale (live updates lost)
    stopFails: false, // the mock's switch: stopping a session fails
    open: {}, // sessions whose How it plays is open
    shownJobs: {}, // kinds whose jobs are listed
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
      device: { name: "Kitchen TV", app: "Google Cast", type: "cast", note: "Cast from Simon’s phone" },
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
      playing: "11.8 Mbps 1080p",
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
        ["Video", "AV1 · 1920×1080 · 6.1 Mbps", "H.264 · 720p · 4 Mbps"],
        ["Audio", "English · Opus · 5.1", ""],
        ["Subtitles", "Off", ""],
        ["Container", "Matroska (MKV)", "HLS, TS segments"],
      ],
      by: "Converted on the processor (software): Quick Sync on this computer doesn’t read AV1.",
      chosen: "Automatic",
      playing: "4 Mbps 720p",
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
    return `<span class="hh-avatar ${size} tone-${p.tone}" aria-hidden="true">${esc(p.name[0])}</span>`;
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
    ["dashboard", "Dashboard"],
    ["history", "History"],
  ];
  function frame(current, body) {
    const playing = visible().length;
    const live =
      ACT.state === "stale"
        ? `<span class="live is-stale">Updated at ${nowPlus(-60)}</span>`
        : `<span class="live">Live</span>`;
    return `<div class="act">
      <a class="area-back" href="#settings">‹ Settings</a>
      <div class="act-head"><div><h1 tabindex="-1">Activity</h1><p class="area-line">What’s playing, what the server is doing, and what was watched.</p></div>${live}</div>
      <nav class="section-links act-tabs" aria-label="Activity">${tabs.map(([id, label]) => `<a href="#activity${id ? "/" + id : ""}"${id === current ? ' aria-current="page"' : ""}>${label}${id === "" ? ` <span class="count">${playing}</span>` : ""}</a>`).join("")}</nav>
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
          <span class="where${s.home ? " is-home" : ""}">${svg(s.home ? "home" : "away")}${s.home ? "Home" : "Away"}</span></div>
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
        <dl class="sess-facts"><dt>Chosen</dt><dd>${esc(s.chosen)}</dd><dt>Playing</dt><dd>${esc(s.playing)}</dd>${s.step ? `<dt>Last step</dt><dd>${esc(s.step)}</dd>` : ""}<dt>Network</dt><dd>${esc(s.way)}${s.address ? `, <span class="mono">${esc(s.address)}</span>` : ""}</dd>${s.device.note ? `<dt>Device</dt><dd>${esc(s.device.note)}</dd>` : ""}${s.live ? `<dt>Channel</dt><dd>${esc(s.live.channel)}, from ${esc(s.live.provider)}’s ${esc(s.live.feed)} feed</dd>` : `<dt>Copy</dt><dd>${esc(s.copy)}, in ${esc(s.fromLibrary)} on ${esc(s.from)}</dd>`}<dt>Started</dt><dd>${nowPlus(-s.at - 120)}</dd></dl>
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
      warn: "Below 5 GB: backups beyond the newest 3 are removed.",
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
    const limit = Object.fromEntries(L.PROVIDERS.map((p) => [p.id, p.limit]));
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
        <ul class="meters">${L.PROVIDERS.map((p) => {
          const n = inUse[p.id] || 0;
          return `<li><span class="m-name">${esc(p.name)}</span><span class="m-fig">${n} of ${p.limit}</span><span class="m-bar" role="meter" aria-label="${esc(p.name)}: connections in use" aria-valuemin="0" aria-valuemax="${p.limit}" aria-valuenow="${n}" aria-valuetext="${n} of ${p.limit}${p.reserve ? `, ${p.reserve} kept for this home` : ""}"><span style="width:${(n / p.limit) * 100}%"></span></span></li>`;
        }).join("")}</ul>
        <p class="srv-note">${who} One of Northwind IPTV’s is kept for this home: paired servers never use it.</p>
      </div>`;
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
    return frame("", `${totals(list)}${low}<div class="np"><div>${cards}</div>${serverAside()}</div>`);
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
      `${A.closeX()}<h2 id="adm-dialog-title">Stop ${esc(who)}’s ${esc(s.work.title)}?</h2>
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

  const TASKS = {
    running: [
      {
        id: "r1",
        kind: "Making seek previews",
        subject: "Tenet (2020), the 1080p copy",
        cls: "Waiting",
        why: "Someone opened it",
        pct: 62,
        holds: "a transcoder slot",
      },
      {
        id: "r2",
        kind: "Reading files",
        subject: "Movies, /volume2/media/Movies",
        cls: "New",
        count: [214, 1280],
        holds: "the disk /volume2",
      },
      {
        id: "r3",
        kind: "Fetching artwork",
        subject: "Slow Horses, season 5",
        cls: "Upkeep",
        holds: "its turn with TMDB",
      },
    ],
    classes: [
      { id: "waiting", name: "Waiting", line: "Someone is waiting on it", kinds: [] },
      { id: "live", name: "Live", line: "It has a deadline", kinds: [] },
      {
        id: "new",
        name: "New",
        line: "Files that just arrived",
        kinds: [
          {
            id: "identify",
            name: "Identifying works",
            n: 38,
            why: "Waiting its turn with TMDB, which limits how fast Bosh asks: the next in 6 seconds",
            icon: "wait",
            jobs: ["The Beast (2026)", "Michael (2026)", "Fall 2: Deadpoint (2026)", "A Talent for Murder (2026)"],
          },
          {
            id: "read",
            name: "Reading files",
            n: 1066,
            why: "Waiting for the disk /volume2: one job at a time on a hard disk",
            icon: "disk",
            jobs: [
              "/volume2/media/Movies/Toy Story 5 (2026)/Toy Story 5.mkv",
              "/volume2/media/Movies/Shrek (2001)/Shrek.mkv",
            ],
          },
        ],
      },
      {
        id: "upkeep",
        name: "Upkeep",
        line: "Work that keeps things right",
        kinds: [
          {
            id: "refresh",
            name: "Refreshing metadata",
            n: 212,
            why: "Giving way to playback: 2 streams need the disk",
            icon: "pause",
            jobs: ["Ted Lasso", "Silo", "Shrinking"],
          },
          {
            id: "artwork",
            name: "Fetching artwork",
            n: 64,
            why: "Waiting its turn with TMDB",
            icon: "wait",
            jobs: ["Slow Horses, season 4", "Dark Matter"],
          },
        ],
      },
      {
        id: "idle",
        name: "Idle",
        line: "Work that can wait for quiet",
        kinds: [
          {
            id: "previews",
            name: "Making seek previews",
            n: 1204,
            why: "Waiting for quiet: something is playing. Quiet hours start at 2:00 AM.",
            icon: "pause",
            jobs: ["Home Alone 2: Lost In New York (1992)", "The Super Mario Galaxy Movie (2026)"],
          },
          {
            id: "markers",
            name: "Finding intros and credits",
            n: 380,
            why: "",
            icon: "clock",
            paused: "Paused by Simon today at 7:12 PM",
            jobs: ["Slow Horses, season 5", "Silo, season 2"],
          },
          {
            id: "cleanup",
            name: "Clean-up",
            n: 1,
            why: "Waiting for quiet: something is playing",
            icon: "clock",
            jobs: ["Old segments in transcode/"],
          },
        ],
      },
    ],
    retrying: [
      {
        id: "f1",
        kind: "Fetching artwork",
        subject: "The Beast (2026)",
        why: "TMDB answered “too many requests”.",
        next: "Try 4 of 13 at 8:58 PM",
      },
      {
        id: "f2",
        kind: "Reading a file",
        subject: "/volume2/media/Movies/Fall 2 (2026)/Fall 2.mkv",
        why: "The file couldn’t be read: an input or output error.",
        next: "Try 2 of 13 at 8:46 PM",
      },
    ],
    coming: [
      ["9:30 PM", "Checking /mnt/nas for new files (it can’t watch for them)"],
      ["3:00 AM", "The daily backup"],
      ["4:00 AM", "Refreshing Movies’ metadata"],
      ["4:00 AM", "Clean-up"],
    ],
  };

  function tasksPage() {
    if (ACT.state === "empty") {
      return frame(
        "tasks",
        `${empty("check", "Nothing waiting", "Bosh is caught up. Work shows here as it’s queued: scans, metadata, previews, backups.")}
        <section class="tasks-sec" aria-labelledby="t-coming"><h2 id="t-coming">Coming up</h2><ul class="coming">${TASKS.coming
          .slice(1)
          .map(([t, w]) => `<li><time>${t}</time><span>${esc(w)}</span></li>`)
          .join("")}</ul></section>`,
      );
    }
    const waitingTotal = TASKS.classes.reduce((t, c) => t + c.kinds.reduce((u, k) => u + k.n, 0), 0);
    // A move from Plex runs as its own job while it's under way (moving-in.js); it's stopped where it's run.
    const runningNow = [window.boshMovingIn?.task(), ...TASKS.running].filter(Boolean);
    const running = `<section class="tasks-sec" aria-labelledby="t-run"><h2 id="t-run">Running now <small>${runningNow.length}</small></h2>
      <ul class="task-list">${runningNow
        .map(
          (
            r,
          ) => `<li class="task"><span class="task-name"><strong>${esc(r.kind)}</strong><small>${esc(r.subject)}</small></span>
        <span class="task-why">${r.pct != null ? `<progress class="scan-bar" max="100" value="${r.pct}" aria-label="${esc(r.kind)}: ${r.pct}%"></progress><span class="num">${r.pct}%</span>` : r.count ? `<progress class="scan-bar" max="${r.count[1]}" value="${r.count[0]}" aria-label="${esc(r.kind)}: ${r.count[0]} of ${r.count[1]}"></progress><span class="num">${r.count[0].toLocaleString("en-US")} of ${r.count[1].toLocaleString("en-US")}</span>` : `${svg("busy", "spin")}<span>Using ${esc(r.holds)}</span>`}</span>
        <span class="task-act">${r.link ? `<a class="btn quiet" href="${r.link}" aria-label="Open ${esc(r.kind)}">Open</a>` : `<button type="button" class="btn quiet" data-job-cancel="${r.id}"${r.pct != null || r.count ? ` data-job-pct="${r.pct ?? Math.round((r.count[0] / r.count[1]) * 100)}"` : ""} aria-label="Cancel ${esc(r.kind)}: ${esc(r.subject)}">Cancel</button>`}</span></li>`,
        )
        .join("")}</ul>
    </section>`;
    const classes = `<section class="tasks-sec" aria-labelledby="t-wait"><h2 id="t-wait">In line <small>${plural(waitingTotal, "job")}</small></h2>
      <p class="sec-line">In order: what someone is waiting on first, then deadlines, new files, upkeep, and what can wait for quiet. Playback comes before all of it.</p>
      ${TASKS.classes
        .filter((c) => c.kinds.length)
        .map(
          (c) => `<div class="cls">
        <div class="cls-head"><h3>${c.name}<small>${c.line}</small></h3><span class="cls-count">${plural(
          c.kinds.reduce((t, k) => t + k.n, 0),
          "job",
        )}</span><span></span></div>
        <ul class="task-list">${c.kinds.map(kindRow).join("")}</ul>
      </div>`,
        )
        .join("")}
      ${(() => {
        const none = TASKS.classes.filter((c) => !c.kinds.length).map((c) => c.name);
        return none.length
          ? `<p class="cls-none">Nothing in ${none.join(" or ")}: ${none.length > 1 ? "no one is waiting on work, and nothing has a deadline" : "it’s empty"}.</p>`
          : "";
      })()}</section>`;
    const retrying = `<section class="tasks-sec" aria-labelledby="t-retry"><h2 id="t-retry">Trying again later <small>${TASKS.retrying.length}</small></h2>
      <p class="sec-line">Tried again with growing waits, 13 times over about two and a half days, then recorded on what they were for and dropped.</p>
      <ul class="task-list">${TASKS.retrying
        .map(
          (
            f,
          ) => `<li class="task"><span class="task-name"><strong>${esc(f.kind)}</strong><small>${esc(f.subject)}</small></span><span class="task-why">${svg("retry")}<span>${esc(f.why)} ${esc(f.next)}.</span></span>
        <span class="task-act"><button type="button" class="btn quiet" data-job-now="${f.id}">Try now</button><button type="button" class="btn quiet" data-job-cancel="${f.id}" aria-label="Cancel ${esc(f.kind)}: ${esc(f.subject)}">Cancel</button></span></li>`,
        )
        .join("")}</ul></section>`;
    const coming = `<section class="tasks-sec" aria-labelledby="t-coming"><h2 id="t-coming">Coming up</h2><ul class="coming">${TASKS.coming.map(([t, w]) => `<li><time>${t}</time><span>${esc(w)}</span></li>`).join("")}</ul></section>`;
    return frame("tasks", running + classes + retrying + coming);
  }
  function kindRow(k) {
    const shown = !!ACT.shownJobs[k.id];
    return `<li class="task${k.paused ? " is-paused" : ""}">
      <span class="task-name"><strong>${esc(k.name)}${k.paused ? '<span class="pill">Paused</span>' : ""}</strong><small>${plural(k.n, "job")} waiting</small></span>
      <span class="task-why">${svg(k.paused ? "pause" : k.icon)}<span>${esc(k.paused || k.why)}</span></span>
      <span class="task-act">
        <button type="button" class="btn quiet" data-kind-jobs="${k.id}" aria-expanded="${shown}" aria-controls="jobs-${k.id}">Jobs</button>
        <button type="button" class="btn ${k.paused ? "secondary" : "quiet"}" data-kind-pause="${k.id}">${k.paused ? "Resume" : "Pause"}</button>
      </span>
      ${shown ? `<ul class="jobs" id="jobs-${k.id}" style="grid-column:1/-1">${k.jobs.map((j, i) => `<li><span class="j-sub"><b>${esc(j)}</b><small>${i === 0 ? "Next" : `Waiting ${i * 4 + 3} minutes`}</small></span><span><button type="button" class="btn quiet" data-job-now="${k.id}-${i}" aria-label="Run now: ${esc(j)}">Run now</button><button type="button" class="btn quiet" data-job-cancel="${k.id}-${i}" aria-label="Cancel: ${esc(j)}">Cancel</button></span></li>`).join("")}</ul>${k.n > k.jobs.length ? `<p class="jobs-more" style="grid-column:1/-1">And ${plural(k.n - k.jobs.length, "more job")}, in the order they’ll run.</p>` : ""}` : `<span id="jobs-${k.id}" hidden></span>`}
    </li>`;
  }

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
    // Bosh was running but not yet counting at first: no columns for the first two hours, or the first day.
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
          ${empty ? '<p class="chart-line">Nothing was sent in this time.</p>' : `<p class="chart-line">Busiest ${r === "24h" ? "at" : "on"} <b>${d.L[peak]}</b>: <b>${gbFmt(sent[peak])}</b> sent. <b>${awayShare}%</b> of everything sent went away from home.${d.uncounted ? ` Counting began ${r === "24h" ? "at" : "on"} <b>${d.L[d.uncounted]}</b>.` : ""}</p>`}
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
      <section class="dash-later" aria-labelledby="c-later"><h2 id="c-later">Later phases</h2>
          <div class="later-pair">
            <div class="later-note">${svg("clock")}<p><strong>Paired servers</strong>, with pairing in phases 2 and 4: what each one’s viewers use here, what this server uses of theirs, and what was relayed.</p></div>
        </div>
      </section>`;
    return frame("dashboard", body);
  }
  // Who Bosh is sending to now (DESIGN.md#sending-now): over the last 10
  // seconds, the busiest first, each with its share of it all.
  const SENDING = [
    { who: "priya", name: "Priya", about: "Living Room Apple TV · Swiftfin 1.3 · At home · 192.168.1.40", kbps: 11800 },
    { who: "alex", name: "Alex", about: "Firefox on Windows · At home · 192.168.1.23", kbps: 6200 },
    {
      who: "grandad",
      name: "Grandad",
      about: "Grandad’s iPad · Infuse 8.1 · Away from home · 81.2.69.160",
      kbps: 4000,
    },
    { who: null, name: "198.51.100.9", about: "Away from home", kbps: 180 },
  ];
  const rate = (k) => (k < 1000 ? `${k} kbps` : `${(k / 1000).toFixed(1)} Mbps`);
  function sendingNow() {
    const rows = ACT.state === "empty" ? [] : SENDING.filter((s) => !s.who || sees(s.who));
    const all = rows.reduce((t, s) => t + s.kbps, 0);
    return `<section class="chart" aria-labelledby="c-sending"><h2 id="c-sending">Sending now</h2>
      ${
        rows.length
          ? `<p class="chart-line">To <b>${rows.length}</b> ${rows.length === 1 ? "client" : "clients"}, <b>${rate(all)}</b>${rows.length === 1 ? "" : " in all"}, over the last 10 seconds.</p>
      <ul class="meters send-meters" aria-label="Sending now">${rows.map((s) => `<li><span class="m-name" title="${esc(s.name)}">${esc(s.name)}</span><span class="m-fig">${rate(s.kbps)}</span><span class="m-sub">${esc(s.about)}</span><span class="m-bar" aria-hidden="true"><span style="width:${Math.max(1, (s.kbps / all) * 100)}%"></span></span></li>`).join("")}</ul>`
          : '<p class="chart-line">Bosh isn’t sending anything right now.</p>'
      }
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

  /* ---------- Rendering ---------- */

  function render(parts) {
    view.classList.add("adm");
    const [, sub = ""] = parts;
    if (!mock.admin) {
      view.innerHTML = `<div class="act"><div class="act-head"><div><h1 tabindex="-1">Activity</h1><p class="area-line">Activity is for the server’s administrators: what everyone is playing, and what the server is doing. What you’ve watched is on your own pages.</p></div></div><a class="btn secondary" href="#home">Go to Home</a></div>`;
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
            : nowPage();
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
    const jobs = t.closest("[data-kind-jobs]");
    if (jobs) {
      const id = jobs.dataset.kindJobs;
      ACT.shownJobs[id] = !ACT.shownJobs[id];
      render(["activity", "tasks"]);
      view.querySelector(`[data-kind-jobs="${id}"]`).focus();
      return;
    }
    const pause = t.closest("[data-kind-pause]");
    if (pause) {
      const k = TASKS.classes.flatMap((c) => c.kinds).find((x) => x.id === pause.dataset.kindPause);
      k.paused = k.paused ? "" : `Paused by ${viewerIsOwner() ? "Simon" : "Jordan"} just now`;
      render(["activity", "tasks"]);
      view.querySelector(`[data-kind-pause="${k.id}"]`).focus();
      A.say(
        k.paused
          ? `${k.name} paused. Jobs of this kind wait until it’s resumed; the rest go on.`
          : `${k.name} resumed.`,
      );
      return;
    }
    const now = t.closest("[data-job-now]");
    if (now) {
      now.setAttribute("aria-disabled", "true");
      now.textContent = "Runs next";
      A.say("It runs next: it’s moved to the front, with what someone is waiting on.");
      return;
    }
    const cancel = t.closest("[data-job-cancel]");
    if (cancel && cancel.dataset.jobPct && !cancel.dataset.armed) {
      cancel.dataset.armed = "1";
      cancel.textContent = "Yes, cancel";
      A.say(`It’s ${cancel.dataset.jobPct}% done and starts over next time. Press again to cancel it.`);
      return;
    }
    if (cancel) {
      const row = cancel.closest("li");
      A.say("Canceled. It’s queued again when it’s next needed, as by the next scan.");
      row.remove();
      return;
    }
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
    <a href="#activity/dashboard">Dashboard</a>
    <a href="#activity/history">History</a>
    <label>State <select id="mock-act-state"><option value="live">Live</option><option value="empty">A new server: nothing playing, nothing waiting</option><option value="stale">Live updates lost</option></select></label>
    <label><input type="checkbox" id="mock-act-jordan"> Signed in as Jordan, an administrator, not the owner</label>
    <label><input type="checkbox" id="mock-act-stopfail"> Stopping a session fails</label>
    <button type="button" id="mock-act-new">Someone starts playing</button>`,
  );
  const rerender = () => {
    syncMenu();
    if (location.hash.startsWith("#activity")) render(location.hash.slice(1).split("/"));
  };
  group.querySelector("#mock-act-state").onchange = (e) => {
    ACT.state = e.target.value;
    rerender();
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
