// Settings → Logs: the server's log or the transcoder's, newest first and
// following new lines; filtered by level, area, time and words; one request's
// lines from both logs; logging more for an hour; copying for a support
// request. The scenes for screenshots come from ?logs= (see the mock group).
(() => {
  const A = window.boshAdmin;
  const { svg } = A,
    esc = escapeText;
  const view = document.querySelector("main");
  A.P.copy = "M8.5 8.5h11v11h-11z M15.5 8.5v-4h-11v11h4";
  A.P.raise = "M12 19.5v-15 M6.5 10l5.5-5.5 5.5 5.5";
  A.P.link = "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1";

  /* ---------- The sample ---------- */

  const NOW = "2026-11-24T10:14:05";
  const REQ = "019ab4c2-7e10-7d3a-b5c1-8f2e94a0d6c3";
  const AREAS = {
    server: [
      ["requests", "Requests"],
      ["sign-in", "Sign-in"],
      ["scan", "Scan"],
      ["metadata", "Metadata"],
      ["playback", "Playback"],
      ["live", "Live TV"],
      ["jobs", "Background work"],
      ["backups", "Backups"],
      ["connections", "Connections"],
      ["database", "Database"],
      ["settings", "Settings"],
    ],
    transcoder: [
      ["streams", "Streams"],
      ["probe", "Probing"],
      ["previews", "Previews"],
      ["hardware", "Hardware"],
      ["ffmpeg", "FFmpeg"],
    ],
  };
  const areaName = (log, id) => (AREAS[log].find((a) => a[0] === id) || [id, id])[1];
  const LEVELS = [
    ["error", "Error"],
    ["warn", "Warning"],
    ["info", "Info"],
    ["debug", "Debug"],
    ["trace", "Trace"],
  ];
  const rank = (lv) => LEVELS.findIndex((l) => l[0] === lv);
  const levelName = (lv) => LEVELS[rank(lv)][1];

  // [time, level, area, message, fields, request]; people by account id only.
  const ffmpegArgs =
    "ffmpeg -hide_banner -nostdin -loglevel level+warning -init_hw_device vaapi=va:/dev/dri/renderD128 -filter_hw_device va -hwaccel vaapi -hwaccel_output_format vaapi -ss 1834.200 -i /volume1/media/Movies/Dune Part Two (2024)/Dune Part Two (2024) Remux-2160p.mkv -map 0:v:0 -map 0:a:1 -c:v hevc_vaapi -b:v 12M -maxrate 14M -bufsize 28M -vf scale_vaapi=w=1920:h=1080:format=nv12,hwmap=derive_device=vaapi -g 96 -keyint_min 96 -sc_threshold 0 -c:a aac -ac 2 -b:a 256k -f hls -hls_time 4 -hls_segment_type fmp4 -hls_flags independent_segments+temp_file -hls_fmp4_init_filename init.mp4 -start_number 458 /volume1/docker/bosh/data/transcode/7f3e/stream.m3u8";
  const SERVER = [
    [
      "2026-11-24T10:14:02.311",
      "info",
      "scan",
      "Scan finished",
      { library: "TV Shows", found: "4,810", new: "3", took: "4m 12s" },
    ],
    [
      "2026-11-24T10:13:58.904",
      "debug",
      "scan",
      "Matched by folder name",
      { path: "/volume1/media/TV/Slow Horses/Season 4", show: "Slow Horses" },
    ],
    [
      "2026-11-24T10:13:41.120",
      "info",
      "metadata",
      "Fetched details",
      { title: "Slow Horses", provider: "TMDB", took: "412 ms" },
    ],
    [
      "2026-11-24T10:13:12.557",
      "debug",
      "scan",
      "Read the file's streams",
      { path: "/volume1/media/TV/Slow Horses/Season 4/S04E06.mkv", streams: "5" },
    ],
    [
      "2026-11-24T10:12:09.330",
      "error",
      "playback",
      "Couldn't start the stream: the transcoder gave up after the hardware encoder failed",
      { work: "film-693134", account: "a3", profile: "p7" },
      REQ,
    ],
    [
      "2026-11-24T10:12:09.328",
      "warn",
      "playback",
      "The transcoder's stream ended before its first segment",
      { stream: "7f3e", after: "1.6 s" },
      REQ,
    ],
    [
      "2026-11-24T10:12:07.702",
      "debug",
      "playback",
      "Chose a conversion",
      { video: "HEVC 2160p → HEVC 1080p", audio: "TrueHD 7.1 → AAC stereo", why: "over the device's limit" },
      REQ,
    ],
    [
      "2026-11-24T10:12:07.418",
      "info",
      "requests",
      "GET /api/v1/items/{id}/playback",
      { account: "a3", device: "d12" },
      REQ,
    ],
    [
      "2026-11-24T10:11:52.004",
      "warn",
      "connections",
      "OpenSubtitles answered slowly",
      { took: "8.2 s", status: "200" },
    ],
    [
      "2026-11-24T10:10:30.871",
      "info",
      "live",
      "Guide refreshed",
      { guide: "Schedules Direct", channels: "412", took: "38 s" },
    ],
    [
      "2026-11-24T10:09:52.018",
      "info",
      "settings",
      "Trusted proxies changed",
      { account: "a1", address: "192.168.1.20", added: "172.18.0.0/16", now: "127.0.0.1, ::1, 172.18.0.0/16" },
    ],
    [
      "2026-11-24T10:09:14.260",
      "warn",
      "sign-in",
      "Sign-in failed: wrong password",
      { account: "a9", address: "192.168.1.41", tries: "2 of 10" },
    ],
    [
      "2026-11-24T10:06:47.512",
      "info",
      "jobs",
      "Seek previews made",
      { copy: "c-2210", frames: "1,412", took: "3m 02s" },
    ],
    [
      "2026-11-24T10:04:01.990",
      "info",
      "playback",
      "Stream started",
      { work: "episode-51120", mode: "Direct Play", account: "a1", profile: "p2" },
    ],
    ["2026-11-24T10:02:33.155", "info", "requests", "GET /api/v1/home", { account: "a1", device: "d4" }],
    ["2026-11-24T10:00:00.002", "info", "jobs", "Checking for changes in 3 libraries", {}],
    ["2026-11-24T09:58:20.440", "info", "sign-in", "Signed in with a passkey", { account: "a1", device: "d4" }],
    [
      "2026-11-24T09:47:12.098",
      "warn",
      "metadata",
      "TMDB has no artwork in Italian; used English",
      { title: "La grande bellezza" },
    ],
    ["2026-11-24T09:31:05.776", "info", "database", "Integrity check passed", { took: "2.4 s" }],
    ["2026-11-24T09:15:44.611", "info", "backups", "Old backups removed", { kept: "12", removed: "1" }],
    [
      "2026-11-24T03:00:41.203",
      "info",
      "backups",
      "Backed up and checked",
      { file: "bosh-2026-11-24-0300.backup", size: "418 MB" },
    ],
    ["2026-11-24T03:00:00.010", "info", "backups", "Backing up", {}],
    [
      "2026-11-23T23:41:18.552",
      "error",
      "live",
      "Couldn't reach Northwind IPTV",
      { cause: "connection refused", retry: "in 5 minutes" },
    ],
    ["2026-11-23T22:08:09.114", "info", "playback", "Stream ended", { work: "film-1538251548", watched: "2h 26m" }],
    [
      "2026-11-23T21:40:52.007",
      "info",
      "playback",
      "Stream started",
      { work: "film-1538251548", mode: "Converting video", account: "a1", profile: "p1" },
    ],
  ];
  const TRANSCODER = [
    ["2026-11-24T10:13:20.118", "info", "previews", "Made seek previews", { copy: "c-2211", frames: "1,388" }],
    [
      "2026-11-24T10:12:09.322",
      "error",
      "streams",
      "Stream 7f3e stopped: hevc_vaapi failed to encode a frame",
      { exit: "1" },
      REQ,
    ],
    [
      "2026-11-24T10:12:09.317",
      "warn",
      "ffmpeg",
      "[hevc_vaapi @ 0x7f4a2c0] Failed to sync surface 0x4: 23 (internal encoding error)",
      {},
      REQ,
    ],
    ["2026-11-24T10:12:07.731", "info", "ffmpeg", ffmpegArgs, {}, REQ],
    [
      "2026-11-24T10:12:07.725",
      "info",
      "streams",
      "Stream 7f3e starting",
      { from: "30:34", to: "HEVC 1080p in HLS", hardware: "Intel Quick Sync" },
      REQ,
    ],
    ["2026-11-24T10:11:12.045", "info", "previews", "Making seek previews", { copy: "c-2211" }],
    [
      "2026-11-24T10:04:02.210",
      "info",
      "probe",
      "Probed",
      { path: "/volume1/media/TV/Andor/Season 2/S02E03.mkv", took: "86 ms" },
    ],
    [
      "2026-11-24T09:58:00.512",
      "info",
      "hardware",
      "Found Intel Quick Sync on /dev/dri/renderD128",
      { encode: "H.264, HEVC", decode: "H.264, HEVC, AV1, VP9" },
    ],
    [
      "2026-11-24T09:58:00.104",
      "info",
      "streams",
      "Transcoder 0.1.0 started",
      { ffmpeg: "8.0.1", limit: "4 conversions" },
    ],
  ];
  // A few lines Scan writes once it's raised to debug, and lines arriving while following.
  const RAISED_SCAN = [
    [
      "2026-11-24T10:14:04.902",
      "debug",
      "scan",
      "Skipped: unchanged since the last scan",
      { path: "/volume1/media/Movies/Arrival (2016)", files: "2" },
    ],
    [
      "2026-11-24T10:14:03.611",
      "trace",
      "scan",
      "Listing a folder",
      { path: "/volume1/media/Movies", entries: "1,204" },
    ],
  ];
  const ARRIVING = [
    ["info", "requests", "GET /api/v1/items/{id}", { account: "a1", device: "d4" }],
    [
      "info",
      "playback",
      "Stream started",
      { work: "episode-51121", mode: "Direct Play", account: "a1", profile: "p2" },
    ],
    ["info", "metadata", "Fetched details", { title: "Andor", provider: "TMDB", took: "288 ms" }],
    ["warn", "connections", "OpenSubtitles answered slowly", { took: "6.9 s", status: "200" }],
  ];

  const q = new URLSearchParams(location.search);
  const scene = q.get("logs") || "";
  const L = {
    level: scene === "filtered" ? "warn" : "all",
    area: scene === "filtered-area" ? "playback" : "all",
    time: scene === "filtered" ? "day" : scene === "between" ? "between" : scene === "older" ? "today" : "hour",
    from: "2026-11-24T10:00",
    to: "2026-11-24T10:15",
    find: scene === "find" ? "Slow Horses" : "",
    // Following: pinned to the newest line at the bottom. Scrolling up stops
    // it, and counts what arrives until Jump to newest or the bottom again.
    following: !["behind", "between", "notranscoder"].includes(scene),
    fresh: [], // lines that arrived since the page opened
    waiting: scene === "behind" ? 12 : 0, // lines that arrived while scrolled up
    // The newest lines are loaded first; older ones as the top is reached.
    page: scene === "older" ? 12 : 400,
    loading: false,
    filtersOpen: false, // phones: the filters behind their summary
    transcoder: scene === "notranscoder" ? "gone" : "on",
    raised: scene === "raised" ? [{ log: "server", area: "scan", level: "debug", until: "2026-11-24T11:14" }] : [],
    open: scene === "long" ? { "transcoder-3": true } : {},
    flash: "",
  };
  if (scene === "empty") Object.assign(L, { level: "error", area: "scan", time: "hour" });
  // Scrolled up while 12 lines came in below.
  if (scene === "behind")
    for (let i = 0; i < 12; i++) {
      const [lv, area, msg, f] = ARRIVING[i % ARRIVING.length];
      const at = new Date(Date.parse(NOW + "Z") + (i + 1) * 3700).toISOString().slice(0, 23);
      L.fresh.push({ id: `fresh-b${i}`, log: "server", at, lv, area, msg, f });
    }

  const clock = new Intl.DateTimeFormat("en-US", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
  const shortClock = new Intl.DateTimeFormat("en-US", { hour: "numeric", minute: "2-digit" });
  const longDay = new Intl.DateTimeFormat("en-US", { month: "long", day: "numeric" });
  const hms = (iso) => clock.format(new Date(iso));
  const ms = (iso) => iso.slice(20, 23);
  const dayName = (d) =>
    d === "2026-11-24" ? "Today" : d === "2026-11-23" ? "Yesterday" : longDay.format(new Date(d));

  const lines = (log) => {
    const raw = log === "server" ? SERVER : TRANSCODER;
    let list = raw.map(([at, lv, area, msg, f, req], i) => ({ id: `${log}-${i}`, log, at, lv, area, msg, f, req }));
    const scan = L.raised.find((r) => r.log === "server" && (r.area === "scan" || r.area === "all"));
    if (log === "server" && scan)
      list = [
        ...RAISED_SCAN.map(([at, lv, area, msg, f], i) => ({ id: `raised-${i}`, log, at, lv, area, msg, f })).filter(
          (l) => rank(l.lv) <= rank(scan.level),
        ),
        ...list,
      ];
    if (log === "server") list = [...L.fresh, ...list];
    list.sort((a, b) => (a.at < b.at ? -1 : 1)); // oldest first, as a terminal reads
    // Without the transcoder, its log stops where it stopped.
    if (log === "transcoder" && L.transcoder === "gone") list = list.filter((l) => l.at < "2026-11-24T10:12:10");
    return list;
  };
  const sinceOf = {
    "15m": "2026-11-24T09:59",
    hour: "2026-11-24T09:14",
    today: "2026-11-24T00:00",
    day: "2026-11-23T10:14",
    week: "2026-11-17T10:14",
  };
  const inTime = (l) => (L.time === "between" ? l.at >= L.from && l.at <= L.to + ":59.999" : l.at >= sinceOf[L.time]);
  const passes = (l, { level = true } = {}) =>
    (!level || L.level === "all" || rank(l.lv) <= rank(L.level)) &&
    (L.area === "all" || l.area === L.area) &&
    inTime(l) &&
    (!L.find || (l.msg + " " + Object.values(l.f).join(" ")).toLowerCase().includes(L.find.toLowerCase()));
  const live = () => L.time !== "between"; // a window ending now can follow

  /* ---------- A line ---------- */

  const LONG = 220;
  function fields(f) {
    const keys = Object.keys(f);
    return keys.length
      ? `&ensp; <span class="lg-fields">${keys.map((k) => `<span class="lg-f"><span class="k">${esc(k)}</span>${esc(f[k])}</span>`).join("")}</span>`
      : "";
  }
  function line(l, { source = false } = {}) {
    const open = !!L.open[l.id],
      long = l.msg.length > LONG;
    const lvIcon = l.lv === "error" ? svg("alert") : "";
    return `<li class="lg-line lv-${l.lv} area-${l.area}${open ? " is-open" : ""}${long ? " is-long" : ""}${l.fresh ? " is-fresh" : ""}" id="lg-${l.id}">
      <button type="button" class="lg-row" data-lg-open="${l.id}" aria-expanded="${open}" aria-controls="lg-${l.id}-more">
        <time datetime="${l.at}">${hms(l.at)}${source ? `<small>.${ms(l.at)}</small>` : ""}</time>
        <span class="lg-lv">${lvIcon}${levelName(l.lv)}</span>
        <span class="lg-area">${source ? `<span class="lg-src">${l.log === "server" ? "Server" : "Transcoder"}</span>` : ""}${esc(areaName(l.log, l.area))}</span>
        <span class="lg-msg"><span class="lg-text">${esc(l.msg)}</span>${fields(l.f)}${long && !open ? `<span class="lg-cut">Show the whole line</span>` : ""}</span>
      </button>
      <div class="lg-more" id="lg-${l.id}-more"${open ? "" : " hidden"}>
        <dl class="facts lg-facts">
          <div><dt>Written</dt><dd>${dayName(l.at.slice(0, 10))}, ${hms(l.at)}.${ms(l.at)}</dd></div>
          <div><dt>File</dt><dd><span class="mono">logs/${l.log === "server" ? "bosh" : "transcoder"}.log</span></dd></div>
          ${l.f.address ? `<div><dt>Place</dt><dd>${esc(window.boshPlaces.place(l.f.address).name)}</dd></div>` : ""}
          ${l.req ? `<div><dt>Request</dt><dd><span class="mono lg-req">${l.req}</span></dd></div>` : ""}
        </dl>
        ${l.f.address ? window.boshPlaces.credit([l.f.address]) : ""}
        <div class="lg-acts">${l.req && !location.hash.includes("/request/") ? `<a class="btn secondary small" href="#settings/logs/request/${l.req}">${svg("link")}All this request's lines</a>` : ""}${isTv() ? "" : `<button type="button" class="btn quiet small" data-lg-copy-one="${l.id}">${svg("copy")}Copy this line</button>`}</div>
      </div>
    </li>`;
  }
  const isTv = () => document.documentElement.classList.contains("tv");

  /* ---------- The page ---------- */

  function tabs(log) {
    const gone = L.transcoder === "gone";
    return `<nav class="section-links lg-tabs" aria-label="Which log">
      <a href="#settings/logs"${log === "server" ? ' aria-current="page"' : ""}>Server</a>
      <a href="#settings/logs/transcoder"${log === "transcoder" ? ' aria-current="page"' : ""}>Transcoder${gone ? `<span class="lg-tab-note"><span class="lg-wide">Not connected</span></span>` : ""}</a>
    </nav>`;
  }

  function raisedNotes(log) {
    return L.raised
      .filter((r) => r.log === log)
      .map(
        (r) =>
          `<div class="lg-raised" role="status">${svg("raise")}<p><strong>${esc(areaName(log, r.area))}</strong> is writing ${r.level === "trace" ? "everything" : "debug lines"} until ${shortClock.format(new Date(r.until))}, then goes back to info.</p><span class="lg-raised-acts"><button type="button" class="btn quiet small" data-lg-extend="${r.area}">Another hour</button><button type="button" class="btn quiet small" data-lg-lower="${r.area}">Back to info now</button></span></div>`,
      )
      .join("");
  }

  function filters(log, all) {
    const lvOpts = [
      ["all", "Everything"],
      ["info", "Info and up"],
      ["warn", "Warnings and errors"],
      ["error", "Errors"],
    ];
    const timeOpts = [
      ["15m", "Last 15 minutes"],
      ["hour", "Last hour"],
      ["today", "Today"],
      ["day", "Last 24 hours"],
      ["week", "Last 7 days"],
      ["between", "Between…"],
    ];
    const opt =
      (cur) =>
      ([v, t]) =>
        `<option value="${v}"${v === cur ? " selected" : ""}>${esc(t)}</option>`;
    return `<form class="lg-filters" id="lg-filters" role="search" aria-label="Filter the log" onsubmit="return false">
      <div class="field"><label for="lg-level">Level</label><div class="control"><select id="lg-level">${lvOpts.map(opt(L.level)).join("")}</select>${svg("down", "chev")}</div></div>
      <div class="field"><label for="lg-area">Area</label><div class="control"><select id="lg-area">${[["all", "All areas"], ...AREAS[log]].map(opt(L.area)).join("")}</select>${svg("down", "chev")}</div></div>
      <div class="field"><label for="lg-time">Time</label><div class="control"><select id="lg-time">${timeOpts.map(opt(L.time)).join("")}</select>${svg("down", "chev")}</div></div>
      <div class="field lg-find"><label for="lg-find">Find</label><div class="control"><input id="lg-find" type="search" value="${esc(L.find)}" spellcheck="false" autocomplete="off" aria-describedby="lg-find-hint"><p class="adm-sr" id="lg-find-hint">Words in a line, or a request id</p></div></div>
      ${
        L.time === "between"
          ? `<div class="lg-between"><div class="field"><label for="lg-from">From</label><input id="lg-from" type="datetime-local" value="${L.from}"></div><div class="field"><label for="lg-to">To</label><input id="lg-to" type="datetime-local" value="${L.to}"></div></div>`
          : ""
      }
    </form>`;
  }

  // Following or not: said politely to a screen reader as it changes.
  const followState = (on) =>
    `<p class="lg-state${on ? " is-live" : ""}" aria-live="polite"><span class="lg-dot${on ? "" : " is-still"}" aria-hidden="true"></span><span>${on ? "Following new lines" : "Reading earlier lines"}</span></p>`;
  function bar(shown, total, log = "server") {
    const sum = L.counts && L.level === "all" ? L.counts : null;
    const counts = sum
      ? [
          ["error", sum.error, "error", "errors"],
          ["warn", sum.warn, "warning", "warnings"],
        ]
          .filter((c) => c[1])
          .map(
            ([lv, n, one, many]) =>
              `<button type="button" class="lg-sum lv-${lv}" data-lg-level="${lv}">${lv === "error" ? svg("alert") : ""}${n} ${n === 1 ? one : many}</button>`,
          )
          .join("")
      : "";
    const copy =
      isTv() || !shown
        ? ""
        : `<button type="button" class="btn quiet small lg-copy" data-lg-copy>${svg("copy")}<span class="lg-wide">Copy ${A.num(shown)} ${shown === 1 ? "line" : "lines"}</span></button>`;
    const state =
      log === "transcoder" && L.transcoder === "gone"
        ? `<p class="lg-state">${svg("clock")}<span>Waiting for the transcoder</span></p>`
        : !live()
          ? `<p class="lg-state">${svg("clock")}<span>${A.num(shown)} ${shown === 1 ? "line" : "lines"}, ${shortClock.format(new Date(L.from)).replace(/ [AP]M$/, "")} to ${shortClock.format(new Date(L.to))}</span></p>`
          : L.following
            ? followState(true)
            : followState(false);
    return `<div class="lg-bar">${state}${counts ? `<span class="lg-sums">${counts}</span>` : ""}<span class="lg-bar-end">${copy}</span></div>`;
  }

  function grouped(list, opts) {
    const days = [...new Set(list.map((l) => l.at.slice(0, 10)))];
    return days
      .map(
        (
          d,
        ) => `<section class="lg-day" aria-labelledby="lgd-${d}">${days.length > 1 || d !== "2026-11-24" ? `<h2 id="lgd-${d}" class="lg-day-h">${dayName(d)}</h2>` : `<h2 id="lgd-${d}" class="adm-sr">${dayName(d)}</h2>`}
        <ol class="lg-list">${list
          .filter((l) => l.at.startsWith(d))
          .map((l) => line(l, opts))
          .join("")}</ol></section>`,
      )
      .join("");
  }

  function emptyResult(log, all) {
    const what = [
      L.level === "error"
        ? "errors"
        : L.level === "warn"
          ? "warnings or errors"
          : L.level === "info"
            ? "lines at info or above"
            : "lines",
      L.area === "all" ? "" : `from ${areaName(log, L.area)}`,
      L.find ? `with “${esc(L.find)}”` : "",
      L.time === "between"
        ? "between those times"
        : {
            "15m": "in the last 15 minutes",
            hour: "in the last hour",
            today: "today",
            day: "in the last 24 hours",
            week: "in the last 7 days",
          }[L.time],
    ]
      .filter(Boolean)
      .join(" ");
    const wider = all.filter((l) => passes(l, { level: false })).length;
    return `<div class="lg-none">${svg("check")}<div><p><strong>No ${what}.</strong></p>${
      L.level !== "all" && wider
        ? `<button type="button" class="btn secondary small" data-lg-reset="level">Show all ${A.num(wider)} lines</button>`
        : `<button type="button" class="btn secondary small" data-lg-reset="all">Clear the filters</button>`
    }</div></div>`;
  }

  const timeWords = () =>
    L.time === "between"
      ? "in this window"
      : {
          "15m": "in the last 15 minutes",
          hour: "in the last hour",
          today: "today",
          day: "in the last 24 hours",
          week: "in the last 7 days",
        }[L.time];
  // Jump to newest: shown once following stops, with what came since.
  function jump() {
    if (!live() || L.following) return "";
    const n = L.waiting;
    return `<button type="button" class="lg-jump" data-lg-jump>${svg("down")}<span>Jump to newest${n ? `<span class="lg-jump-n"> · ${n} new ${n === 1 ? "line" : "lines"}</span>` : ""}</span></button>`;
  }
  // Phones: the filters fold behind one line saying what's chosen.
  function filterSummary(log) {
    const lv = { all: "Everything", info: "Info and up", warn: "Warnings and errors", error: "Errors" }[L.level];
    const parts = [
      lv,
      L.area === "all" ? "All areas" : areaName(log, L.area),
      L.time === "between"
        ? "Between two times"
        : cap(
            timeWords()
              .replace(/^in the /, "")
              .replace(/^today$/, "today"),
          ),
      L.find ? `“${esc(L.find)}”` : "",
    ].filter(Boolean);
    return `<button type="button" class="lg-sumline" data-lg-filters aria-expanded="${L.filtersOpen}" aria-controls="lg-filters">${svg("manage")}<span>${parts.join(" · ")}</span>${svg("down", "chev")}</button>`;
  }
  const cap = (t) => t[0].toUpperCase() + t.slice(1);

  function logPage(log) {
    const all = lines(log);
    const matched = all.filter((l) => passes(l));
    const list = matched.slice(-L.page); // the newest page; older ones load at the top
    const total = all.filter(inTime).length;
    const near = all.filter((l) => passes(l, { level: false }));
    L.counts = { error: near.filter((l) => l.lv === "error").length, warn: near.filter((l) => l.lv === "warn").length };
    const gone =
      log === "transcoder" && L.transcoder === "gone"
        ? `<div class="notice trouble">${svg("offline")}<div><p><strong>The transcoder isn't connected, since ${shortClock.format(new Date("2026-11-24T10:12:09"))}.</strong> Bosh is starting it again. Below is what it wrote before it stopped.</p><a class="btn secondary small" href="#settings/playback">Go to Playback</a></div></div>`
        : "";
    return `${A.areaHead("logs", { extra: `<button type="button" class="btn secondary" data-lg-raise>${svg("raise")}Log more detail…</button>` })}
      ${L.flash ? `<p class="notice done flash" role="status">${svg("check")}<span>${L.flash}</span></p>` : ""}
      ${tabs(log)}
      ${gone}
      ${raisedNotes(log)}
      <div class="lg-tools${L.filtersOpen ? " is-open" : ""}">${filterSummary(log)}${filters(log, all)}${bar(matched.length, total, log)}</div>
      <p class="adm-sr" role="status" id="lg-count">${A.num(matched.length)} lines</p>
      <div class="lg-pane${live() && !L.following ? " is-behind" : ""}">
        <div class="lg-scroll" tabindex="0" role="region" aria-label="Log lines">
          ${
            !matched.length
              ? emptyResult(log, all)
              : `${
                  matched.length > list.length
                    ? `<p class="lg-top is-more">${svg("busy", "spin")}<span>Loading earlier lines…</span></p>`
                    : `<p class="lg-top">${L.time === "week" ? "The log starts here: it keeps 4 files of 10 MB, back to November 17." : `Nothing earlier ${timeWords()}. A longer time shows more; the log goes back to November 17.`}</p>`
                }${grouped(list)}`
          }
        </div>
        ${jump()}
      </div>`;
  }

  function requestPage(id) {
    const all = [...lines("server"), ...lines("transcoder")]
      .filter((l) => l.req === id)
      .sort((a, b) => (a.at < b.at ? -1 : 1));
    const nS = all.filter((l) => l.log === "server").length,
      nT = all.length - nS;
    const head = `${A.areaHead("logs", { title: "One request", back: ["#settings/logs", "Logs"] })}`;
    if (!all.length)
      return `${head}<div class="lg-none">${svg("search")}<div><p><strong>No lines carry the request id <span class="mono">${esc(id)}</span>.</strong> The log keeps 4 files of 10 MB a log, back to November 17 here; an older request's lines are gone.</p><a class="btn secondary small" href="#settings/logs">See the whole log</a></div></div>`;
    const first = all[0],
      last = all[all.length - 1];
    const worst = all.some((l) => l.lv === "error") ? "error" : all.some((l) => l.lv === "warn") ? "warn" : "";
    return `${head}
      ${L.flash ? `<p class="notice done flash" role="status">${svg("check")}<span>${L.flash}</span></p>` : ""}
      <div class="lg-req-head">
        <p class="lg-req-what"><strong>${esc(all.find((l) => l.area === "requests")?.msg || "A request")}</strong></p>
        <dl class="facts lg-req-facts">
          <div><dt>Request id</dt><dd><span class="mono lg-req">${esc(id)}</span></dd></div>
          <div><dt>When</dt><dd>${dayName(first.at.slice(0, 10))}, ${hms(first.at)} to ${hms(last.at)}</dd></div>
          <div><dt>Lines</dt><dd>${nS} in the server's log${nT ? `, ${nT} in the transcoder's` : ""}</dd></div>
          <div><dt>Outcome</dt><dd>${worst ? `<span class="lg-worst lv-${worst}">${worst === "error" ? `${svg("alert")}Ended in an error` : "Finished, with a warning"}</span>` : "Finished"}</dd></div>
        </dl>
      </div>
      <div class="lg-bar"><p class="lg-state">${svg("list")}<span>Oldest first, as it happened</span></p><span class="lg-bar-end">${isTv() ? "" : `<button type="button" class="btn quiet small" data-lg-copy>${svg("copy")}<span>Copy<span class="lg-wide"> ${all.length} lines</span></span></button>`}</span></div>
      <ol class="lg-list lg-story">${all.map((l) => line(l, { source: true })).join("")}</ol>`;
  }

  function page(parts) {
    const [, , sub = "", id = ""] = parts;
    if (sub === "request") return requestPage(decodeURIComponent(id));
    return logPage(sub === "transcoder" ? "transcoder" : "server");
  }
  const logOf = () => (location.hash.startsWith("#settings/logs/transcoder") ? "transcoder" : "server");

  /* ---------- Following, and the scrolling area ---------- */

  // Desktop and TV: the lines scroll in their own area, filling the window
  // under the filters. Phones: the page scrolls, the filters stuck at the top.
  const phone = () => matchMedia("(max-width: 680px)").matches;
  const pane = () => view.querySelector(".lg-scroll");
  const scroller = () => (phone() ? document.scrollingElement : pane());
  const atBottom = () => {
    const el = scroller();
    if (!el) return true;
    const slack = phone() ? 120 : 24; // phones: the bottom bar covers the page's foot
    return el.scrollHeight - el.scrollTop - el.clientHeight < slack;
  };
  const toBottom = () => {
    const el = scroller();
    if (el) el.scrollTop = el.scrollHeight;
  };
  function size() {
    const p = view.querySelector(".lg-pane");
    if (!p) return;
    if (phone()) return p.style.removeProperty("height");
    // Down to the window's foot, less the page's own bottom padding.
    // A TV's zoom: the box's place is measured zoomed, its height set unzoomed.
    const z = parseFloat(getComputedStyle(document.documentElement).zoom) || 1;
    const room = (innerHeight - p.getBoundingClientRect().top - scrollY) / z - 24;
    // A small TV's lines reach below its foot. Until they're being read, room under the newest keeps it on the screen:
    // whole, or from its start, under its day. The area is never too short for that start (with the 1px rules under
    // the line and the area).
    const el = pane();
    const newest = [...el.querySelectorAll(".lg-line")].at(-1);
    const day = newest?.closest(".lg-day")?.querySelector(".lg-day-h");
    const row = newest?.querySelector(".lg-row");
    const start = isTv() && row && room < 240 ? row.offsetHeight + (day?.offsetHeight || 0) + 2 : 0;
    p.style.height = `${Math.max(isTv() ? 240 : 320, room, start)}px`;
    const least = Math.max(room + 16, (newest?.offsetHeight || 0) + (day?.offsetHeight || 0));
    const under = isTv() && newest && room < 240 && !el.matches(":focus-within") ? el.clientHeight - least : 0;
    const was = el.style.paddingBottom;
    el.style.paddingBottom = under > 0 ? `${under}px` : "";
    if (el.style.paddingBottom !== was && L.following) toBottom();
  }
  for (const turn of ["focusin", "focusout"])
    document.addEventListener(turn, (e) => {
      const el = isTv() && e.target.closest?.(".lg-scroll");
      if (el && !el.contains(e.relatedTarget)) size();
    });
  addEventListener("resize", () => onLogs() && !location.hash.includes("/request/") && size());

  function setFollowing(on) {
    if (L.following === on) return;
    L.following = on;
    if (on) L.waiting = 0;
    const b = view.querySelector(".lg-bar .lg-state");
    if (b) {
      // Changed in place, so the live region stays and is read out.
      const t = document.createElement("div");
      t.innerHTML = followState(on);
      b.className = t.firstElementChild.className;
      b.innerHTML = t.firstElementChild.innerHTML;
    }
    const j = view.querySelector(".lg-jump");
    if (on) j?.remove();
    else if (!j) view.querySelector(".lg-pane")?.insertAdjacentHTML("beforeend", jump());
    size();
    // Desktop and TV: the button takes a strip under the lines, so it never covers the newest.
    view.querySelector(".lg-pane")?.classList.toggle("is-behind", !on && live());
  }
  function updateJump() {
    const j = view.querySelector(".lg-jump");
    if (j) j.outerHTML = jump();
  }

  // Older lines, when the top is reached: added above, keeping the reader's place.
  function loadOlder() {
    if (L.loading) return;
    const top = view.querySelector(".lg-top.is-more");
    if (!top) return;
    L.loading = true;
    A.later(() => {
      L.loading = false;
      const el = scroller(),
        before = el.scrollHeight;
      L.page += 20;
      const keepFollowing = L.following;
      route();
      size();
      const after = scroller();
      after.scrollTop = after.scrollHeight - before + el.scrollTop;
      L.following = keepFollowing;
    }, 700);
  }

  function onScroll() {
    if (!onLogs() || location.hash.includes("/request/") || !live()) return;
    const el = scroller();
    if (!el) return;
    if (el.scrollTop < 60) loadOlder();
    if (L.ignoreScroll) return;
    setFollowing(atBottom());
  }
  addEventListener("scroll", () => phone() && onScroll(), { passive: true });
  document.addEventListener("scroll", (e) => e.target.classList?.contains("lg-scroll") && onScroll(), {
    capture: true,
    passive: true,
  });

  let tick = null,
    n = 0;
  function mount(parts) {
    clearTimeout(tick);
    if (parts[2] === "request") return;
    size();
    // Opens on the newest line, at the bottom.
    L.ignoreScroll = true;
    requestAnimationFrame(() => {
      size();
      if (scene === "behind" || scene === "long") {
        const el = scroller();
        const target = view.querySelector(scene === "long" ? "#lg-transcoder-3" : "#lg-server-11");
        if (target)
          el.scrollTop += target.getBoundingClientRect().top - (phone() ? 300 : el.getBoundingClientRect().top + 8);
        // Someone reading these lines with a remote has focus in them. Otherwise it's on Logs in the list (tv.js).
        if (isTv()) {
          const rows = [...view.querySelectorAll(".lg-scroll .lg-row")];
          const { bottom } = scroller().getBoundingClientRect();
          const seen = rows.filter((r) => r.getBoundingClientRect().bottom <= bottom + 1);
          (scene === "long" ? target?.querySelector(".lg-row") : seen.at(-1) || rows.at(-1))?.focus({
            preventScroll: true,
          });
        }
      } else toBottom();
      requestAnimationFrame(() => (L.ignoreScroll = false));
    });
    if (parts[2] === "transcoder" || !live() || scene) return;
    // A new line every few seconds; it stays pinned to the bottom while following.
    tick = A.later(function arrive() {
      if (!onLogs() || logOf() !== "server" || parts[2]) return;
      const [lv, area, msg, f] = ARRIVING[n++ % ARRIVING.length];
      const at = new Date(Date.parse(NOW) + n * 3100 + 120 * n).toISOString().slice(0, 23);
      const l = { id: `fresh-${n}`, log: "server", at: at.replace("Z", ""), lv, area, msg, f, fresh: true };
      L.fresh.push(l);
      if (passes(l)) {
        const lists = view.querySelectorAll(".lg-day .lg-list");
        lists[lists.length - 1]?.insertAdjacentHTML("beforeend", line(l));
        l.fresh = false;
        if (L.following) {
          L.ignoreScroll = true;
          toBottom();
          requestAnimationFrame(() => (L.ignoreScroll = false));
        } else {
          L.waiting++;
          updateJump();
        }
      }
      tick = A.later(arrive, 3100);
    }, 3100);
  }

  /* ---------- Logging more for an hour ---------- */

  function raiseDialog() {
    const log = logOf();
    const base = log === "server" ? "info" : "info";
    A.openDialog(
      `<h2 id="adm-dialog-title">Log more detail for an hour</h2>
      <p class="dialog-lede">It goes back to ${base} after the hour, or sooner if the server restarts.</p>
      <form id="lg-raise-form" class="dialog-form" novalidate>
        <div class="field"><label for="lg-raise-area">Area of the ${log === "server" ? "server" : "transcoder"}</label><div class="control"><select id="lg-raise-area">${AREAS[log].map(([v, t]) => `<option value="${v}"${v === "scan" ? " selected" : ""}>${t}</option>`).join("")}<option value="all">Every area</option></select>${svg("down", "chev")}</div></div>
        <fieldset class="seg"><legend>How much</legend><div class="seg-track">
          <label><input type="radio" name="lg-raise-level" value="debug" checked><span>Debug</span></label>
          <label><input type="radio" name="lg-raise-level" value="trace"><span>Everything</span></label>
        </div></fieldset>
        <p class="hint" id="lg-raise-hint" hidden>Everything (trace) can write thousands of lines a minute, and the log keeps only 40 MB.</p>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Log more until ${shortClock.format(new Date("2026-11-24T11:14"))}</button></div>
      </form>`,
      false,
    );
    const D = A.dialogEl();
    A.editing({ ready: true });
    D.querySelector("#lg-raise-area").focus();
    D.querySelectorAll("[name=lg-raise-level]").forEach(
      (r) => (r.onchange = () => (D.querySelector("#lg-raise-hint").hidden = r.value !== "trace" || !r.checked)),
    );
    D.querySelector("#lg-raise-form").onsubmit = (ev) => {
      ev.preventDefault();
      const area = D.querySelector("#lg-raise-area").value,
        level = D.querySelector("[name=lg-raise-level]:checked").value;
      L.raised = L.raised.filter((r) => !(r.log === log && r.area === area));
      L.raised.push({ log, area, level, until: "2026-11-24T11:14" });
      A.closeDialog();
      route();
      A.say(`${areaName(log, area)} logs more detail until 11:14 AM.`);
      view.querySelector(".lg-raised button")?.focus();
    };
  }

  /* ---------- Copying ---------- */

  // Said where it was asked for, in place of the button, without moving the page.
  function copied(n, where) {
    where.outerHTML = `<p class="lg-copied" role="status">${svg("check")}<span>Copied ${A.num(n)} ${n === 1 ? "line" : "lines"}, with titles, paths and names as placeholders (<span class="mono">title-17</span>), as a support bundle has them.</span></p>`;
  }

  /* ---------- Events ---------- */

  const onLogs = () => location.hash.startsWith("#settings/logs");
  document.addEventListener("click", (e) => {
    if (!onLogs() && !e.target.closest("#lg-raise-form")) return;
    const t = e.target;
    const o = t.closest("[data-lg-open]");
    if (o) {
      const id = o.dataset.lgOpen,
        li = o.closest(".lg-line");
      L.open[id] = !L.open[id];
      const tmp = document.createElement("ol");
      const all = [...lines("server"), ...lines("transcoder")];
      tmp.innerHTML = line(
        all.find((l) => l.id === id),
        { source: location.hash.includes("/request/") },
      );
      li.replaceWith(tmp.firstElementChild);
      view.querySelector(`#lg-${CSS.escape(id)} .lg-row`).focus();
      return;
    }
    if (t.closest("[data-lg-raise]")) return raiseDialog();
    if (t.closest("[data-lg-jump]")) {
      setFollowing(true);
      L.ignoreScroll = true;
      toBottom();
      requestAnimationFrame(() => (L.ignoreScroll = false));
      const rows = view.querySelectorAll(".lg-row");
      return rows[rows.length - 1]?.focus({ preventScroll: true });
    }
    if (t.closest("[data-lg-filters]")) {
      L.filtersOpen = !L.filtersOpen;
      view.querySelector(".lg-tools").classList.toggle("is-open", L.filtersOpen);
      return t.closest("[data-lg-filters]").setAttribute("aria-expanded", L.filtersOpen);
    }
    const ex = t.closest("[data-lg-extend]");
    if (ex) {
      const r = L.raised.find((x) => x.area === ex.dataset.lgExtend);
      r.until = "2026-11-24T12:13";
      route();
      return A.say(`Until ${shortClock.format(new Date(r.until))}.`);
    }
    const lo = t.closest("[data-lg-lower]");
    if (lo) {
      L.raised = L.raised.filter((x) => x.area !== lo.dataset.lgLower);
      L.flash = `${esc(areaName(logOf(), lo.dataset.lgLower))} is back to info.`;
      route();
      return view.querySelector("h1").focus();
    }
    const rs = t.closest("[data-lg-reset]");
    if (rs) {
      if (rs.dataset.lgReset === "level") L.level = "all";
      else Object.assign(L, { level: "all", area: "all", time: "hour", find: "" });
      route();
      return view.querySelector("#lg-level").focus();
    }
    if (t.closest("[data-lg-copy]"))
      return copied(view.querySelectorAll(".lg-line").length, t.closest("[data-lg-copy]"));
    if (t.closest("[data-lg-copy-one]")) return copied(1, t.closest("[data-lg-copy-one]"));
    const lvb = t.closest("[data-lg-level]");
    if (lvb) {
      L.level = lvb.dataset.lgLevel;
      route();
      return view.querySelector("#lg-level").focus();
    }
  });
  // A remote's arrows: Up and Down move a line at a time (the area scrolls
  // with focus, and moving up through them stops following); Right, which
  // has nothing else to reach from a line, goes to Jump to newest.
  document.addEventListener("keydown", (e) => {
    if (!onLogs() || !e.target.classList?.contains("lg-row")) return;
    const rows = [...view.querySelectorAll(".lg-row")],
      i = rows.indexOf(e.target);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      const next = rows[i + (e.key === "ArrowDown" ? 1 : -1)];
      if (next) {
        e.preventDefault();
        if (e.key === "ArrowUp" && live()) {
          setFollowing(false);
          // A line cut at the top scrolls by so little that it still counts as the bottom.
          L.ignoreScroll = true;
          requestAnimationFrame(() => (L.ignoreScroll = false));
        }
        next.focus();
        next.scrollIntoView({ block: "nearest" });
      }
    } else if (e.key === "ArrowRight" && view.querySelector(".lg-jump")) {
      e.preventDefault();
      view.querySelector(".lg-jump").focus();
    }
  });
  document.addEventListener("change", (e) => {
    if (!onLogs()) return;
    const id = e.target.id;
    if (!["lg-level", "lg-area", "lg-time", "lg-from", "lg-to"].includes(id)) return;
    if (id === "lg-level") L.level = e.target.value;
    if (id === "lg-area") L.area = e.target.value;
    if (id === "lg-time") L.time = e.target.value;
    if (id === "lg-from") L.from = e.target.value;
    if (id === "lg-to") L.to = e.target.value;
    route();
    view.querySelector(`#${id}`)?.focus();
  });
  document.addEventListener("input", (e) => {
    if (!onLogs() || e.target.id !== "lg-find") return;
    const v = e.target.value.trim();
    // A request id goes to that request's lines.
    if (/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(v)) {
      L.find = "";
      location.hash = `#settings/logs/request/${v.toLowerCase()}`;
      return;
    }
    L.find = e.target.value;
    clearTimeout(L.findTick);
    L.findTick = setTimeout(() => {
      const pos = e.target.selectionStart;
      route();
      const f = view.querySelector("#lg-find");
      f.focus();
      f.setSelectionRange(pos, pos);
    }, 250);
  });
  // A done notice is for the visit it reports on.
  let flashAt = "";
  renderHooks.push(() => {
    if (L.flash && flashAt && location.hash !== flashAt) L.flash = "";
    flashAt = L.flash ? location.hash : "";
  });

  window.boshAreas ||= {};
  window.boshAreas.logs = { page, mount };

  const group = addMock(
    "Logs",
    `
    <a href="#settings/logs">The server's log, following</a>
    <a href="#settings/logs/transcoder">The transcoder's log, with a long line</a>
    <a href="#settings/logs/request/${REQ}">One request, from an error's request id</a>
    <a href="#settings/logs/request/019ab001-0000-7000-8000-000000000000">A request older than the log</a>
    <label><input type="checkbox" id="mock-lg-gone"> The transcoder isn't connected</label>
    <label><input type="checkbox" id="mock-lg-raised"> Scan raised to debug</label>
    <p class="mock-note">Scroll the lines up to stop following; a line arrives every few seconds. Screenshots' scenes: ?logs=behind (scrolled up, 12 new lines), ?logs=older (earlier lines loading at the top).</p>`,
  );
  group.querySelector("#mock-lg-gone").checked = L.transcoder === "gone";
  group.querySelector("#mock-lg-raised").checked = !!L.raised.length;
  group.querySelector("#mock-lg-gone").onchange = (e) => {
    L.transcoder = e.target.checked ? "gone" : "on";
    L.following = !e.target.checked;
    if (onLogs()) route();
  };
  group.querySelector("#mock-lg-raised").onchange = (e) => {
    L.raised = e.target.checked ? [{ log: "server", area: "scan", level: "debug", until: "2026-11-24T11:14" }] : [];
    if (onLogs()) route();
  };
})();
