// Live TV (phase 3, designed ahead of it): the guide, the channel grid, a
// program's detail, the live player with its pause buffer, recordings
// (the schedule with its conflicts, what was recorded, and the rules), and the states: no
// providers yet, a channel offline, a guide that has run out, a profile
// limited to some groups. Settings → Live TV is live-admin.js.
// Loaded after index.html's script and the other feature scripts; uses
// their globals. What live-admin.js and the work pages use is on window.boshLive.
//
// Routes: #live                      the guide (today)
//         #live/day-<n>              the guide on another day (0 to 6)
//         #live/channels             what's on now, for zapping
//         #live/program/<id>         a program's detail, over the guide
//         #live/recordings[/recorded|/rules]  the schedule, what was recorded, or the rules
//         #live/rule/<id|new-<program>|series-<program>>  a rule's editor
//         #live/recordings/rules/state-library-removed    the rules, one whose library was removed
//         #live/rule/<id>/state-library-removed           that rule
//         #live/watch/<channel>[/state-<name>]           the live player
(() => {
  const esc = escapeText;
  const view = document.querySelector("main");

  // Drawn icons, 24×24, stroked like the rest of the mockup.
  const I = {
    live: "M12 12h.01 M8.5 8.5a5 5 0 0 0 0 7 M15.5 8.5a5 5 0 0 1 0 7 M5.6 5.6a9 9 0 0 0 0 12.8 M18.4 5.6a9 9 0 0 1 0 12.8",
    star: "M12 3.8l2.5 5.2 5.6.7-4.1 3.9 1 5.6L12 16.5l-5 2.7 1-5.6-4.1-3.9 5.6-.7z",
    left: "M14.5 6l-6 6 6 6",
    right: "M9.5 6l6 6-6 6",
    up: "M6 14.5l6-6 6 6",
    down: "M6 9.5l6 6 6-6",
    search: "M15.5 15.5 21 21 M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0",
    clock: "M12 7.5V12l3 2 M20.5 12a8.5 8.5 0 1 1-17 0 8.5 8.5 0 0 1 17 0",
    play: "M8 5.6v12.8a.6.6 0 0 0 .9.5l10.2-6.4a.6.6 0 0 0 0-1L8.9 5.1a.6.6 0 0 0-.9.5z",
    pause: "M7.5 5h2.5v14H7.5zM14 5h2.5v14H14z",
    rec: "M12 7a5 5 0 1 0 0 10 5 5 0 0 0 0-10z",
    series: "M4 7h11v11H4z M8 4h12v12",
    close: "M6 6l12 12M18 6L6 18",
    alert: "M12 3.8L2.8 19.5h18.4z M12 9.8v4.6M12 17v.1",
    offline: "M3 3l18 18 M8.6 5.3A6.5 6.5 0 0 1 18 10.2a4.5 4.5 0 0 1 2.6 7.3 M16.6 19H7a5 5 0 0 1-2.2-9.5",
    guide: "M3.5 5h17v14h-17z M3.5 9.5h17 M9 9.5V19",
    chUp: "M7 14l5-5 5 5 M5 19h14",
    chDown: "M7 10l5 5 5-5 M5 5h14",
    back10:
      "M12 4a8 8 0 1 1-8 8M12 4l2.6-2.4M12 4l2.6 2.4M9.4 10.3l1.5-1v6M15.2 9.3c.9 0 1.5 1.3 1.5 2.9s-.6 2.9-1.5 2.9-1.5-1.3-1.5-2.9.6-2.9 1.5-2.9z",
    fwd10:
      "M12 4a8 8 0 1 0 8 8M12 4L9.4 1.6M12 4L9.4 6.4M9.4 10.3l1.5-1v6M15.2 9.3c.9 0 1.5 1.3 1.5 2.9s-.6 2.9-1.5 2.9-1.5-1.3-1.5-2.9.6-2.9 1.5-2.9z",
    toLive: "M5 6l7 6-7 6z M13 6l7 6-7 6z",
    volume: "M4 9.5h3.5L12 5.5v13l-4.5-4H4z M15.5 9a4 4 0 0 1 0 6 M18 6.5a7.5 7.5 0 0 1 0 11",
    full: "M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5",
    subtitles: "M3.5 5.5h17v13h-17z M7 11h4M13.5 11h3.5M7 14.5h7M16.5 14.5h.5",
    minimize: "M6 9l6 6 6-6",
    expand: "M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7",
    keyboard: "M3 6.5h18v11H3z M7 10h.5M10.5 10h.5M14 10h.5M17 10h.5M7 13.5h.5M17 13.5h.5M9.5 13.5h5",
    swap: "M4 8h13l-3-3 M20 16H7l3 3",
    link: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
    pencil: "M4 20h4L19 9l-4-4L4 16z M13.5 6.5l4 4",
    check: "M5 12.5l4.5 4.5L19 7.5",
    calendar: "M4 6h16v14H4z M4 10h16 M8 3.5v4 M16 3.5v4",
    lock: "M6.5 10.5h11v9h-11z M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5",
    plus: "M12 5v14M5 12h14",
    minus: "M6 12h12",
    home: "M4 11l8-7 8 7v9H4z M10 20v-5h4v5",
    tv: "M3 7h18v13H3z M8 2l4 5 4-5",
    film: "M3 5h18v14H3z M7 5v14 M17 5v14 M3 9h4 M3 15h4 M17 9h4 M17 15h4",
    priority: "M12 4v16 M6 10l6-6 6 6",
    pin: "M9 3.5h6l-.8 6.2 3.3 3.3H6.5l3.3-3.3z M12 13v7.5",
    cast: "M3 9V5h18v14h-7M3 13a8 8 0 0 1 8 8M3 17a4 4 0 0 1 4 4M3 21h.1",
    stop: "M7 7h10v10H7z",
    computer: "M4 4h16v12H4z M4 16l-2 4h20l-2-4",
  };
  const icon = (n, cls = "") =>
    `<svg class="lv-icon ${cls}" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${I[n]}"/></svg>`;
  const filled = (n) =>
    `<svg class="lv-icon lv-filled" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${I[n]}"/></svg>`;

  /* ---------- The clock ---------- */

  // The mockup's now: Tuesday, November 24, 2026, 8:42 PM. Times are minutes
  // from that day's midnight; a day's guide runs 6:00 AM to 2:00 AM.
  const NOW = 20 * 60 + 42;
  const FROM = 6 * 60,
    TO = 26 * 60;
  const dayDates = Array.from({ length: 7 }, (_, i) => new Date(2026, 10, 24 + i));
  const dayName = new Intl.DateTimeFormat("en-US", { weekday: "long" });
  const dayShort = new Intl.DateTimeFormat("en-US", { weekday: "short", month: "short", day: "numeric" });
  const dayLabel = (d) => (d === 0 ? "Today" : d === 1 ? "Tomorrow" : dayName.format(dayDates[d]));
  const dayLong = (d) => `${dayLabel(d)}, ${dayShort.format(dayDates[d]).replace(/^\w+, /, "")}`;
  function clock(m, withDay = false) {
    const mm = ((m % 1440) + 1440) % 1440,
      h = Math.floor(mm / 60),
      x = mm % 60;
    return `${((h + 11) % 12) + 1}:${String(x).padStart(2, "0")} ${h < 12 ? "AM" : "PM"}`;
  }
  // "8:00–9:00 PM": the first time drops its AM or PM when both share it.
  function span(a, b) {
    const A = clock(a),
      B = clock(b);
    return A.slice(-2) === B.slice(-2) ? `${A.slice(0, -3)}–${B}` : `${A}–${B}`;
  }
  const mins = (n) => (n >= 60 ? `${Math.floor(n / 60)} hr${n % 60 ? " " + (n % 60) + " min" : ""}` : `${n} min`);
  const whenOn = (d, m) => `${d === 0 ? (m >= 17 * 60 ? "Tonight" : "Today") : dayLabel(d)} at ${clock(m)}`;

  /* ---------- Providers, groups and channels ---------- */

  // The providers, in the administrators' order. The connections in use are
  // the sample's: Robin watches World 24 and Silo records on Drama Box.
  const PROVIDERS = [
    {
      id: "iptv",
      name: "Northwind IPTV",
      kind: "xtream",
      limit: 2,
      limitKnown: true,
      reserve: 1,
      feeds: 1284,
      groups: 41,
    },
    {
      id: "hdhr",
      name: "HDHomeRun FLEX 4K",
      kind: "hdhomerun",
      limit: 4,
      limitKnown: true,
      reserve: 0,
      feeds: 38,
      groups: 1,
    },
    { id: "m3u", name: "Backup playlist", kind: "m3u", limit: 1, limitKnown: false, reserve: 0, feeds: 212, groups: 9 },
  ];
  // Groups in their order on this server: the administrators' where they set it, then the providers'.
  const GROUPS = ["Local", "News", "Sport", "Movies", "Entertainment", "Kids", "Documentaries", "Music"];
  // [id, number, name, group, monogram, tone, feeds as provider:quality, guide, state, region]
  const CH = [
    ["kbsh", "2.1", "KBSH", "Local", "K2", 1, ["hdhr:HD"], "sd"],
    ["metro", "4.1", "Metro 4", "Local", "M4", 2, ["hdhr:HD", "iptv:FHD"], "sd"],
    ["seven", "7.1", "Seven", "Local", "7", 3, ["hdhr:HD", "iptv:HD", "m3u:SD"], "sd"],
    ["public", "13.1", "Public 13", "Local", "P13", 4, ["hdhr:HD"], "sd"],
    ["world", "101", "World 24", "News", "W24", 1, ["iptv:HD", "m3u:SD"], "xmltv", "", "US"],
    ["ledger", "102", "Ledger Business", "News", "LB", 2, ["iptv:HD"], "xmltv"],
    ["worlduk", "104", "World 24", "News", "W24", 1, ["iptv:HD"], "xmltv", "", "UK"],
    ["field1", "201", "Field Sports 1", "Sport", "F1", 3, ["iptv:FHD", "iptv:4K"], "iptv"],
    ["field2", "202", "Field Sports 2", "Sport", "F2", 3, ["iptv:FHD"], "iptv"],
    ["racing", "203", "Racing Live", "Sport", "RL", 4, ["m3u:SD"], "xmltv", "offline"],
    ["cin1", "301", "Cinema One", "Movies", "C1", 1, ["iptv:FHD", "m3u:HD"], "iptv"],
    ["classics", "302", "Cinema Classics", "Movies", "CC", 2, ["iptv:HD"], "iptv"],
    ["family", "303", "Cinema Family", "Movies", "CF", 3, ["iptv:HD"], "iptv"],
    ["pilot", "401", "Pilot", "Entertainment", "Pi", 4, ["iptv:FHD"], "iptv"],
    ["drama", "402", "Drama Box", "Entertainment", "DB", 1, ["iptv:HD", "m3u:SD"], "iptv"],
    ["laugh", "403", "Laugh", "Entertainment", "La", 2, ["iptv:HD"], "iptv"],
    ["tiny", "501", "Tiny", "Kids", "Ti", 3, ["iptv:HD"], "iptv"],
    ["junior", "502", "Junior", "Kids", "Jr", 4, ["iptv:HD", "m3u:SD"], "iptv"],
    ["planet", "601", "Planet Docs", "Documentaries", "PD", 1, ["iptv:HD"], "iptv"],
    ["loud", "701", "Loud", "Music", "Lo", 2, ["m3u:HD"], null],
  ].map(([id, num, name, group, mono, tone, feeds, guide, state, region]) => ({
    id,
    region: region || "",
    num,
    name,
    group,
    mono,
    tone,
    feeds: feeds.map((f) => {
      const [prov, q] = f.split(":");
      return { prov, q };
    }),
    guide,
    offline: state === "offline",
  }));
  // Drawn logos for some channels, as a provider sends them: wide wordmarks,
  // a tall crest, an emblem over its name, square badges; one drawn white (for
  // dark screens) and one dark (for light ones). The rest have none, so they
  // show their initials. Every one is fitted whole in the same plate.
  const svg = (w, h, body) =>
    "data:image/svg+xml," +
    encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} ${h}" font-family="Helvetica,Arial,sans-serif">${body}</svg>`,
    );
  const LOGOS = {
    // A wide wordmark drawn white, with a globe.
    world: svg(
      262,
      52,
      `<circle cx="26" cy="26" r="20" fill="none" stroke="#fff" stroke-width="5"/><path d="M6 26h40M26 6c-10 12-10 28 0 40M26 6c10 12 10 28 0 40" fill="none" stroke="#fff" stroke-width="3"/><text x="58" y="40" font-size="38" font-weight="800" fill="#fff" letter-spacing="-1">WORLD 24</text>`,
    ),
    // Dark, two lines: drawn for light screens.
    ledger: svg(
      180,
      70,
      `<text x="2" y="40" font-size="44" font-weight="900" fill="#14202b" letter-spacing="-2">LEDGER</text><rect x="2" y="48" width="174" height="3" fill="#c8102e"/><text x="3" y="68" font-size="15" font-weight="700" fill="#14202b" letter-spacing="7">BUSINESS</text>`,
    ),
    // A tall crest.
    seven: svg(
      60,
      84,
      `<path d="M4 4h52v46c0 16-12 26-26 31C16 76 4 66 4 50z" fill="#1d4ed8"/><path d="M4 4h52v46c0 16-12 26-26 31C16 76 4 66 4 50z" fill="none" stroke="#fff" stroke-width="3"/><text x="30" y="58" font-size="50" font-weight="900" fill="#fff" text-anchor="middle">7</text>`,
    ),
    // A round badge.
    metro: svg(
      80,
      80,
      `<circle cx="40" cy="40" r="38" fill="#e11d48"/><text x="40" y="53" font-size="36" font-weight="900" fill="#fff" text-anchor="middle" letter-spacing="-2">M4</text>`,
    ),
    // An emblem over its name: cropping top and bottom loses the name.
    pilot: svg(
      110,
      104,
      `<g transform="translate(55 52)"><path d="M0 0L-38-18A42 42 0 0 1-22-38z" fill="#f59e0b"/><path d="M0 0L-22-38A42 42 0 0 1 0-44z" fill="#ef4444"/><path d="M0 0L0-44A42 42 0 0 1 22-38z" fill="#8b5cf6"/><path d="M0 0L22-38A42 42 0 0 1 38-18z" fill="#0ea5e9"/></g><text x="55" y="98" font-size="34" font-weight="900" fill="#fff" text-anchor="middle" letter-spacing="1">PILOT</text>`,
    ),
    // A very wide wordmark, drawn right to its own edge.
    planet: svg(
      300,
      40,
      `<circle cx="26" cy="20" r="16" fill="#16a34a"/><ellipse cx="26" cy="20" rx="24" ry="6" fill="none" stroke="#bbf7d0" stroke-width="3" transform="rotate(-18 26 20)"/><text x="58" y="32" font-size="32" font-weight="800" fill="#f0fdf4" letter-spacing="1">PLANET DOCS</text>`,
    ),
    // Two lines in a box, filled to its edge.
    cin1: svg(
      130,
      62,
      `<rect width="130" height="62" fill="#991b1b"/><text x="65" y="30" font-size="25" font-weight="900" fill="#fff" text-anchor="middle" letter-spacing="2">CINEMA</text><text x="65" y="54" font-size="20" font-weight="700" fill="#fecaca" text-anchor="middle" letter-spacing="8">ONE</text>`,
    ),
    // A slanted square badge.
    field1: svg(
      96,
      72,
      `<path d="M14 4h80L82 68H2z" fill="#ea580c"/><text x="46" y="50" font-size="36" font-weight="900" font-style="italic" fill="#fff" text-anchor="middle">FS1</text>`,
    ),
  };
  // Edged in white and in black: neither a light nor a dark plate suits it.
  LOGOS.laugh = svg(
    176,
    56,
    `<text x="2" y="44" font-size="46" font-weight="900" fill="#fff" letter-spacing="-1">LA</text><text x="66" y="44" font-size="46" font-weight="900" fill="#111" letter-spacing="-1">UGH</text>`,
  );
  LOGOS.worlduk = LOGOS.world;
  // The plate each logo gets, by what its outer edge (where it meets the plate) is drawn in: mostly white or
  // light, a dark plate; mostly dark ink, a light one; colors, or a box of its own, the theme's plate. The
  // server works this out once from the picture; here it's given.
  const PLATE = {
    world: "dark",
    worlduk: "dark",
    seven: "dark",
    pilot: "dark",
    planet: "dark",
    ledger: "light",
    laugh: "mid",
  };
  // The logos that are boxes, filled to their edge all round, by width over height: their corners are rounded as the plate's are. The
  // client sees which are as they load; here it's given.
  const BOX = { cin1: 130 / 62 };

  /* ---------- A large lineup ---------- */

  // Globe IPTV: one Xtream account with 25,312 channels in 2,048 groups from 80
  // regions, as the providers that sell the whole world send them. Its groups
  // carry a region prefix ("UK| Sport"); 14 have none ("24/7 Movies"). Made up
  // here, seeded, so it's the same every load. Off until the mockup's control
  // turns it on: S.big is 'off', 'chosen' (what the import kept) or 'all'.
  const BIG = (() => {
    const REGIONS = [
      ["US", "United States", 3],
      ["UK", "United Kingdom", 3],
      ["CA", "Canada", 2],
      ["IE", "Ireland", 1],
      ["AU", "Australia", 2],
      ["NZ", "New Zealand", 1],
      ["FR", "France", 3],
      ["DE", "Germany", 3],
      ["ES", "Spain", 3],
      ["IT", "Italy", 3],
      ["PT", "Portugal", 2],
      ["NL", "Netherlands", 2],
      ["BE", "Belgium", 2],
      ["CH", "Switzerland", 1],
      ["AT", "Austria", 1],
      ["SE", "Sweden", 2],
      ["NO", "Norway", 1],
      ["DK", "Denmark", 1],
      ["FI", "Finland", 1],
      ["IS", "Iceland", 1],
      ["PL", "Poland", 2],
      ["CZ", "Czechia", 1],
      ["SK", "Slovakia", 1],
      ["HU", "Hungary", 1],
      ["RO", "Romania", 2],
      ["BG", "Bulgaria", 1],
      ["GR", "Greece", 2],
      ["CY", "Cyprus", 1],
      ["TR", "Turkey", 3],
      ["RS", "Serbia", 1],
      ["HR", "Croatia", 1],
      ["SI", "Slovenia", 1],
      ["BA", "Bosnia and Herzegovina", 1],
      ["AL", "Albania", 1],
      ["MK", "North Macedonia", 1],
      ["UA", "Ukraine", 1],
      ["LT", "Lithuania", 1],
      ["LV", "Latvia", 1],
      ["EE", "Estonia", 1],
      ["IL", "Israel", 1],
      ["IN", "India", 3],
      ["PK", "Pakistan", 2],
      ["BD", "Bangladesh", 1],
      ["LK", "Sri Lanka", 1],
      ["NP", "Nepal", 1],
      ["CN", "China", 2],
      ["HK", "Hong Kong", 1],
      ["TW", "Taiwan", 1],
      ["JP", "Japan", 2],
      ["KR", "South Korea", 2],
      ["PH", "Philippines", 2],
      ["VN", "Vietnam", 1],
      ["TH", "Thailand", 1],
      ["MY", "Malaysia", 1],
      ["ID", "Indonesia", 1],
      ["SG", "Singapore", 1],
      ["AE", "United Arab Emirates", 2],
      ["SA", "Saudi Arabia", 2],
      ["QA", "Qatar", 1],
      ["KW", "Kuwait", 1],
      ["EG", "Egypt", 2],
      ["MA", "Morocco", 1],
      ["DZ", "Algeria", 1],
      ["TN", "Tunisia", 1],
      ["NG", "Nigeria", 1],
      ["GH", "Ghana", 1],
      ["KE", "Kenya", 1],
      ["ZA", "South Africa", 2],
      ["ET", "Ethiopia", 1],
      ["MX", "Mexico", 3],
      ["BR", "Brazil", 3],
      ["AR", "Argentina", 2],
      ["CO", "Colombia", 2],
      ["CL", "Chile", 1],
      ["PE", "Peru", 1],
      ["VE", "Venezuela", 1],
      ["EC", "Ecuador", 1],
      ["DO", "Dominican Republic", 1],
      ["PR", "Puerto Rico", 1],
      ["JM", "Jamaica", 1],
    ].map(([code, name, size]) => ({ code, name, size }));
    // A group's kind gives its programs their pool (and the import its defaults).
    const KINDS = [
      ["Entertainment", "Entertainment"],
      ["News", "News"],
      ["Sport", "Sport"],
      ["Movies", "Movies"],
      ["Kids", "Kids"],
      ["Documentaries", "Documentaries"],
      ["Music", "Music"],
      ["Lifestyle", "Entertainment"],
      ["Religious", "Entertainment"],
      ["Regional", "Local"],
      ["4K", "Movies"],
      ["Sport PPV", "Sport"],
      ["Series 24/7", "Entertainment"],
      ["Movies 24/7", "Movies"],
      ["Shopping", "Entertainment"],
      ["Radio", "Music"],
      ["Adult", "Entertainment"],
    ];
    const SPORTS = [
      "Football",
      "Basketball",
      "Baseball",
      "Hockey",
      "Cricket",
      "Rugby",
      "Tennis",
      "Golf",
      "Motorsport",
      "Boxing & MMA",
      "Racing",
      "Cycling",
    ];
    const AREAS = [
      "North",
      "South",
      "East",
      "West",
      "Capital",
      "Coast",
      "Islands",
      "Valley",
      "Northeast",
      "Southeast",
      "Midwest",
      "Southwest",
      "Mountain",
      "Lakes",
      "Plains",
      "Delta",
      "Highlands",
      "Borders",
      "Bay",
      "Central",
    ];
    const SYL = [
      "Nor",
      "Vel",
      "Ar",
      "Bel",
      "Cas",
      "Dor",
      "Ema",
      "Fen",
      "Gal",
      "Hal",
      "Ira",
      "Jun",
      "Kal",
      "Lum",
      "Mer",
      "Nova",
      "Ost",
      "Pra",
      "Quin",
      "Ros",
      "Sol",
      "Tor",
      "Uma",
      "Vista",
      "Wen",
      "Xen",
      "Yor",
      "Zen",
    ];
    let seed = 20261127;
    const rnd = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
    const groups = [];
    for (const r of REGIONS) {
      const base = KINDS.slice(0, r.size === 3 ? 17 : r.size === 2 ? 12 : 7);
      for (const [k, pool] of base) groups.push({ name: `${r.code}| ${k}`, region: r.code, kind: k, pool });
      // The big regions split sport by kind and local channels by area.
      if (r.size >= 2)
        for (const s of SPORTS.slice(0, r.size === 3 ? 12 : 6))
          groups.push({ name: `${r.code}| Sport: ${s}`, region: r.code, kind: "Sport", pool: "Sport" });
      if (r.size === 3)
        for (const a of AREAS)
          groups.push({ name: `${r.code}| Local: ${a}`, region: r.code, kind: "Regional", pool: "Local" });
    }
    // The 14 with no region.
    for (const n of [
      "24/7 Movies",
      "24/7 Series",
      "24/7 Kids",
      "Events",
      "PPV Events",
      "Music Videos",
      "Radio World",
      "Religious World",
      "Sport Replays",
      "4K World",
      "Test Channels",
      "Holiday",
      "Adult World",
      "New This Week",
    ])
      groups.push({
        name: n,
        region: "",
        kind: n.includes("Movies")
          ? "Movies"
          : n.includes("Kids")
            ? "Kids"
            : n.includes("Sport") || n.includes("Events")
              ? "Sport"
              : n.includes("Adult")
                ? "Adult"
                : "Entertainment",
        pool: n.includes("Movies")
          ? "Movies"
          : n.includes("Kids")
            ? "Kids"
            : n.includes("Sport") || n.includes("Events")
              ? "Sport"
              : n.includes("Music") || n.includes("Radio")
                ? "Music"
                : "Entertainment",
      });
    // Pad to 2,048 with more local areas in the largest regions.
    const large = REGIONS.filter((x) => x.size === 3);
    for (let i = 0; groups.length < 2048; i++) {
      const r = large[i % large.length],
        a = Math.floor(i / large.length);
      groups.push({
        name: `${r.code}| Local: ${AREAS[a % AREAS.length]} ${2 + Math.floor(a / AREAS.length)}`,
        region: r.code,
        kind: "Regional",
        pool: "Local",
      });
    }
    groups.length = 2048;
    // Channels per group: a few to a few dozen, scaled to 25,312.
    const raw = groups.map(
      (g) => (g.kind === "Regional" ? 4 : g.kind === "Sport PPV" ? 30 : 6) + Math.floor(rnd() * 22),
    );
    const sum = raw.reduce((a, b) => a + b, 0);
    let left = 25312;
    groups.forEach((g, i) => {
      g.count = i === groups.length - 1 ? left : Math.max(1, Math.round((raw[i] * 25312) / sum));
      left -= g.count;
    });
    if (groups[groups.length - 1].count < 1) {
      const fix = 1 - groups[groups.length - 1].count;
      groups[0].count -= fix;
      groups[groups.length - 1].count = 1;
    }
    groups.forEach((g) => {
      g.region ||= "";
    });
    // One group writes its country another way: the United States' list then has two called Sport, told apart by tag.
    groups.find((g) => g.name === "US| Local: North").name = "USA| Sport";
    const byName = new Map(groups.map((g) => [g.name, g]));
    const regionOf = (code) => REGIONS.find((r) => r.code === code);
    for (const r of REGIONS) {
      const gs = groups.filter((g) => g.region === r.code);
      r.groups = gs.length;
      r.channels = gs.reduce((a, g) => a + g.count, 0);
    }
    // What the import kept: everything from the United States (the server's country) but its adult, shopping and radio
    // groups, and the main groups from the United Kingdom. The rest is hidden, and kept.
    const KEEP_UK = ["Entertainment", "News", "Sport", "Movies", "Kids", "Documentaries"];
    const chosenByDefault = (g) =>
      (g.region === "US" && !["Adult", "Shopping", "Radio"].includes(g.kind)) ||
      (g.region === "UK" && !g.name.includes(":") && KEEP_UK.includes(g.kind));
    const shown = new Set(groups.filter(chosenByDefault).map((g) => g.name));
    // The channels, made when first asked for: numbered from 1001 in the provider's order.
    let channels = null,
      chMap = null;
    function all() {
      if (channels) return channels;
      channels = [];
      chMap = new Map();
      let n = 1001,
        s2 = 7;
      for (const g of groups)
        for (let i = 0; i < g.count; i++) {
          s2 = (s2 * 31 + 17) % 9973;
          const base = SYL[s2 % SYL.length] + SYL[(s2 >> 3) % SYL.length].toLowerCase();
          const tail =
            g.kind === "Sport PPV"
              ? ` PPV ${i + 1}`
              : g.kind === "Regional"
                ? ` ${g.name.split(": ")[1] || ""}`
                : i % 3
                  ? ` ${(i % 9) + 1}`
                  : "";
          const name = `${base}${tail}`.replace(/\s+/g, " ").trim();
          const c = {
            id: "g" + n,
            num: String(n),
            name,
            group: g.name,
            mono: base.slice(0, 1) + (tail.trim().match(/\d+/)?.[0] || base.slice(1, 2)),
            tone: (n % 4) + 1,
            feeds: [{ prov: "globe", q: i % 5 ? "HD" : "FHD" }],
            guide: i % 11 === 10 ? null : "iptv",
            offline: false,
            pool: g.pool,
            big: true,
          };
          channels.push(c);
          chMap.set(c.id, c);
          n++;
        }
      return channels;
    }
    const byId = (id) => (all(), chMap.get(id));
    // The groups a member sees, and the channels in them.
    const visibleGroupNames = () => groups.filter((g) => mode() === "all" || shown.has(g.name)).map((g) => g.name);
    const mode = () => S.big;
    const visible = () => {
      if (mode() === "off") return [];
      const ok = new Set(visibleGroupNames());
      return all().filter((c) => ok.has(c.group));
    };
    // The groups an administrator chose as where a profile starts, until it pins its own.
    const picks = ["US| Entertainment", "US| News", "US| Sport", "US| Movies", "US| Kids"];
    const provider = {
      id: "globe",
      name: "Globe IPTV",
      kind: "xtream",
      limit: 4,
      limitKnown: true,
      reserve: 1,
      feeds: 25312,
      groups: 2048,
      regions: 80,
      big: true,
    };
    return {
      REGIONS,
      groups,
      byName,
      regionOf,
      shown,
      chosenByDefault,
      all,
      byId,
      visible,
      visibleGroupNames,
      picks,
      provider,
      mode,
    };
  })();
  const chById = (id) => CH.find((c) => c.id === id) || (id?.[0] === "g" && S.big !== "off" ? BIG.byId(id) : undefined);
  const chLabel = (c) => `${c.num} ${c.name}`;

  /* ---------- Programs ---------- */

  const showOf = (id) => shows.find((s) => s.id === id);
  const epOf = (id, s, e) =>
    showOf(id)
      ?.seasons.find((x) => x.number === s)
      ?.episodes.find((x) => x[0] === e);
  const filmOf = (id) => films.find((f) => f[0] === id);
  // A program matched to an episode or a film carries the work's picture and summary.
  const ep = (show, s, e, extra = {}) => ({ work: { kind: "episode", show, s, e }, ...extra });
  const film = (id, extra = {}) => ({ work: { kind: "film", id }, ...extra });
  // Tonight, by hand: [start, length, title, details]. Before 6 PM and after, filler from each group's pool.
  const EVENING = {
    kbsh: [
      [1080, 60, "KBSH News at 6", { live: true }],
      [1140, 30, "Wheel of Chance"],
      [1170, 30, "Quiz Night"],
      [1200, 60, "Harbor Patrol", { line: "S3 E8 · Low Tide", fresh: true, rule: "r-harbor" }],
      [1260, 60, "Late Edition"],
      [1320, 35, "KBSH News at 10", { live: true }],
      [1355, 65, "The Late Hour"],
      [1420, 60, "Comedy Hour"],
      [1480, 80, "Overnight News"],
    ],
    metro: [
      [1080, 60, "Metro 4 News", { live: true }],
      [1140, 60, "Kitchen Rescue", { line: "S2 E11" }],
      [1200, 30, "Shrinking", ep("show-shrinking", 3, 3)],
      [1230, 30, "Shrinking", ep("show-shrinking", 3, 4)],
      [1260, 60, "Metro Mysteries"],
      [1320, 30, "Metro 4 News at 10", { live: true }],
      [1350, 60, "Night Talk", { live: true }],
      [1410, 150, "Overnight"],
    ],
    seven: [
      [1080, 60, "Seven News", { live: true }],
      [1140, 60, "Antiques Hunt"],
      [1200, 60, "Slow Horses", ep("show-slow-horses", 5, 4)],
      [1260, 60, "Slow Horses", ep("show-slow-horses", 5, 5)],
      [1320, 30, "Seven News Late", { live: true }],
      [1350, 70, "Late with Lou"],
      [1420, 140, "Overnight"],
    ],
    public: [
      [1080, 60, "Evening Report", { live: true }],
      [1140, 60, "Nature’s Year", { line: "Winter" }],
      [1200, 90, "Concert Hall", { line: "The Brahms Requiem" }],
      [1290, 60, "Frontline Stories"],
      [1350, 60, "Evening Report Late"],
      [1410, 150, "Public 13 Overnight"],
    ],
    world: [
      [1080, 30, "World 24 News", { live: true }],
      [1110, 30, "Business Today", { live: true }],
      [1140, 30, "World 24 News", { live: true }],
      [1170, 30, "Sportsdesk", { live: true }],
      [1200, 60, "World Tonight", { live: true }],
      [1260, 25, "World 24 News", { live: true }],
      [1285, 5, "Weather", { live: true }],
      [1290, 30, "Clickbait", { line: "Tech, every week" }],
      [1320, 60, "World 24 News", { live: true }],
      [1380, 180, "World 24 Overnight", { live: true }],
    ],
    worlduk: [
      [1080, 60, "World 24 News", { live: true }],
      [1140, 30, "In Conversation", { line: "With the week’s guests" }],
      [1170, 60, "World 24 News", { live: true }],
      [1230, 30, "The Briefing", { live: true }],
      [1260, 30, "Tech Week"],
      [1290, 270, "World 24 Overnight", { live: true }],
    ],
    ledger: [
      [1080, 60, "Markets Close", { live: true }],
      [1140, 60, "Deal or Dud"],
      [1200, 60, "The Founders"],
      [1260, 5, "Market Minute", { live: true }],
      [1265, 5, "Headlines", { live: true }],
      [1270, 5, "Weather", { live: true }],
      [1275, 45, "Markets Asia", { live: true }],
      [1320, 240, "Ledger Overnight"],
    ],
    field1: [
      [1050, 60, "Pre-match", { live: true }],
      [1110, 135, "Football: City v United", { live: true, line: "Premier Cup, quarter-final" }],
      [1245, 75, "Match of the Night"],
      [1320, 60, "Fight Night Classics"],
      [1380, 180, "Sport Overnight"],
    ],
    field2: [
      [1020, 240, "Tennis: Finals", { live: true, line: "Day 6" }],
      [1260, 60, "Golf Tonight"],
      [1320, 60, "Cycling Highlights"],
      [1380, 180, "Field Sports 2 Overnight"],
    ],
    racing: [
      [1080, 120, "Racing Tonight", { live: true }],
      [1200, 120, "Greyhound Racing", { live: true }],
      [1320, 240, "Racing Replay"],
    ],
    cin1: [
      [1170, 150, "Tenet", film("film-1538251548")],
      [1320, 115, "Heart of the Beast", film("film-6808370288", { rule: "r-beast" })],
      [1435, 125, "The Hunger Games", film("film-521035514")],
    ],
    classics: [
      [1080, 115, "Rear Window", { line: "1954" }],
      [1195, 130, "Vertigo", { line: "1958" }],
      [1325, 120, "North by Northwest", { line: "1959" }],
      [1445, 115, "Rope", { line: "1948" }],
    ],
    family: [
      [1080, 105, "Home Alone", film("film-344796733")],
      [1185, 120, "Home Alone 2: Lost In New York", film("film-581019360")],
      [1305, 90, "Shrek", film("film-1338530881")],
      [1395, 165, "Family Overnight"],
    ],
    pilot: [
      [1080, 30, "Shrinking", ep("show-shrinking", 3, 1)],
      [1110, 30, "Shrinking", ep("show-shrinking", 3, 2)],
      [1140, 60, "The Comedy Store"],
      [1200, 60, "Ted Lasso", ep("show-ted-lasso", 4, 9)],
      [1260, 60, "Ted Lasso", ep("show-ted-lasso", 4, 10)],
      [1320, 60, "Late Laughs"],
      [1380, 180, "Pilot Overnight"],
    ],
    drama: [
      [1080, 60, "The Night Desk", { line: "S1 E3 · Proof", rule: "r-desk" }],
      [1140, 60, "Silo", ep("show-silo", 2, 6)],
      [1200, 60, "Silo", ep("show-silo", 2, 7, { rule: "r-silo", recording: true })],
      [1260, 60, "Silo", ep("show-silo", 2, 8, { rule: "r-silo" })],
      [1320, 60, "Dark Matter", ep("show-dark-matter", 1, 3)],
      [1380, 180, "Drama Box Overnight"],
    ],
    laugh: [
      [1080, 30, "Sketch Hour"],
      [1110, 30, "Sketch Hour"],
      [1140, 90, "Stand-up Special", { line: "Mo Rani: Live at the Palace" }],
      [1230, 60, "Panel Show", { fresh: true }],
      [1290, 60, "Laugh Lines"],
      [1350, 210, "Laugh Overnight"],
    ],
    tiny: [
      [1080, 30, "Puddle Jumpers"],
      [1110, 30, "Moon & Bear"],
      [1140, 30, "Night Lights"],
      [1170, 600, "Tiny is resting", { line: "Back at 6:00 AM" }],
    ],
    junior: [
      [1050, 90, "Shrek", film("film-1338530881")],
      [1140, 102, "Toy Story 5", film("film-6791110621")],
      [1242, 98, "The Super Mario Galaxy Movie", film("film-1886871755")],
      [1340, 220, "Junior Overnight"],
    ],
    planet: [
      [1080, 60, "Deep Oceans", { line: "The Abyss" }],
      [1140, 60, "Wild Cities"],
      [1200, 60, "The Last Glaciers", { fresh: true }],
      [1260, 60, "Deep Oceans", { line: "The Shallows" }],
      [1320, 240, "Planet Docs Overnight"],
    ],
  };
  const POOLS = {
    Local: ["Morning Show", "Midday News", "Daytime Court", "Gameshow Gold", "Afternoon Movie"],
    News: ["World 24 News", "Newsday", "Business Today", "The Briefing"],
    Sport: ["Sport Centre", "Classic Matches", "Training Ground", "Live: Snooker"],
    Movies: ["Matinee", "Afternoon Feature", "The Double Bill"],
    Entertainment: ["Repeat Run", "Quiz Afternoon", "Home Makeover", "Talk Back"],
    Kids: ["Cartoon Club", "Puddle Jumpers", "Moon & Bear", "Block Builders"],
    Documentaries: ["Wild Cities", "How It’s Made Here", "Deep Oceans"],
    Music: ["Loud"],
  };
  const progCache = {};
  // A channel's programs on a day, as {id, at, len, title, line, work, …}.
  function programs(c, d = 0) {
    const key = c.id + "/" + d;
    if (progCache[key]) return progCache[key];
    let list = [];
    if (c.guide === null) list = [];
    else {
      const evening = (EVENING[c.id] || [])
        .filter((p) => p[1])
        .map(([at, len, title, x = {}]) => {
          const p = { at, len, title, ...x };
          // Tomorrow and after: the evening's shape again, with the next episodes where there are some.
          if (d > 0) {
            Object.assign(p, { recording: false, rule: undefined, fresh: false });
            if (x.work?.kind === "episode") {
              const n = x.work.e + d * (x.work.show === "show-slow-horses" ? 0 : 1);
              p.work = { ...x.work, e: n };
              if (!epOf(p.work.show, p.work.s, n)) {
                p.work = null;
                p.line = "Repeat";
              }
            }
          }
          return p;
        });
      // The daytime is the group's pool, seeded by the channel and the day, so it stays put.
      let t = FROM,
        seed = [...c.id].reduce((n, ch) => n + ch.charCodeAt(0), d * 7);
      const firstEvening = evening.length ? evening[0].at : TO;
      const pool = POOLS[c.pool || c.group];
      while (t < firstEvening) {
        const len = [30, 60, 60, 90, 120][seed % 5],
          title = pool[seed % pool.length];
        list.push({ at: t, len: Math.min(len, firstEvening - t), title, line: "" });
        t += len;
        seed = (seed * 31 + 7) % 997;
      }
      list.push(...evening);
    }
    list.sort((a, b) => a.at - b.at);
    list.forEach((p, i) => {
      p.id = `${c.id}-${d}-${i}`;
      p.ch = c.id;
      p.day = d;
    });
    // Tomorrow on Pilot: Stick's new episode, which a rule records (Simon's).
    if (c.id === "pilot" && d === 1) {
      const p = list.find((x) => x.at === 1260);
      Object.assign(p, {
        title: "Stick",
        work: { kind: "episode", show: "show-stick", s: 2, e: 5 },
        fresh: true,
        rule: "r-stick",
        line: "",
      });
    }
    // Thursday at 9: three recordings want Northwind IPTV, which has two connections.
    if (d === 2) {
      if (c.id === "pilot") {
        const p = list.find((x) => x.at === 1260);
        Object.assign(p, {
          title: "Ted Lasso",
          work: { kind: "episode", show: "show-ted-lasso", s: 4, e: 3 },
          line: "",
          rule: "r-lasso",
          conflict: true,
        });
      }
      if (c.id === "drama") {
        const p = list.find((x) => x.at === 1260);
        Object.assign(p, { title: "The Night Desk", work: null, line: "S1 E5 · Sources", rule: "r-desk", fresh: true });
      }
      if (c.id === "field1") {
        const p = list.find((x) => x.at === 1245) || list.find((x) => x.at >= 1200);
        Object.assign(p, {
          title: "Football: Rovers v Albion",
          work: null,
          line: "Premier Cup, semi-final",
          live: true,
          rule: "r-football",
        });
      }
    }
    // Friday: the other airing of Thursday's Ted Lasso, late.
    if (c.id === "pilot" && d === 3)
      list.push({
        id: `pilot-3-late`,
        ch: "pilot",
        day: 3,
        at: 1385,
        len: 30,
        title: "Ted Lasso",
        work: { kind: "episode", show: "show-ted-lasso", s: 4, e: 3 },
        line: "Repeat",
      });
    // A guide that has run out: Schedules Direct's account lapsed, so the antenna channels stop at 10 PM.
    if (S.guideOut && c.guide === "sd")
      list = list.filter((p) => d === 0 && p.at < 1320).map((p) => ({ ...p, len: Math.min(p.len, 1320 - p.at) }));
    progCache[key] = list;
    return list;
  }
  const clearPrograms = () => Object.keys(progCache).forEach((k) => delete progCache[k]);
  const progById = (id) => {
    const [c, d] = id.split("-");
    const ch = chById(c);
    return ch
      ? programs(ch, Number(d)).find((p) => p.id === id) || (id.endsWith("-") && Number(d) === 0 ? onNow(ch) : null)
      : null;
  };
  // (A channel's id and day with no number, as the mockup's links give it, is what's on now.)
  const onNow = (c) => programs(c, 0).find((p) => p.at <= NOW && NOW < p.at + p.len);
  const nextOf = (c, p) => programs(c, p?.day ?? 0).find((x) => x.at >= (p ? p.at + p.len : NOW));
  // The work's words and picture.
  function workOf(p) {
    const w = p?.work;
    if (!w) return null;
    if (w.kind === "episode") {
      const s = showOf(w.show),
        e = epOf(w.show, w.s, w.e);
      if (!s || !e) return null;
      return {
        kind: "episode",
        title: s.title,
        code: `S${w.s} E${w.e}`,
        name: e[1],
        line: `S${w.s} E${w.e} · ${e[1]}`,
        summary: e[4],
        art: e[5],
        backdrop: s.backdrop?.src,
        href: `#show/${s.id}/season-${w.s}/episode-${w.e}`,
        key: `${s.id}/${w.s}/${w.e}`,
        missing: !!e[6]?.missing,
        aired: e[3],
        showId: s.id,
      };
    }
    const f = filmOf(w.id);
    if (!f) return null;
    const num = f[0].replace("film-", "");
    return {
      kind: "film",
      title: bareTitle(f[1], f[2]),
      line: `${f[2]} · ${f[3]}`,
      summary: f[4],
      art: `backdrops/${num}.webp`,
      backdrop: `backdrops/${num}.webp`,
      href: `#title/${f[0]}`,
      year: f[2],
    };
  }
  const progLine = (p) => {
    const w = workOf(p);
    return w ? (w.kind === "episode" ? w.line : String(w.year)) : p.line || "";
  };

  /* ---------- Recordings ---------- */

  // Rules, as recording rules are: whose, what, which channel, padding, how many to keep, priority.
  const RULES = [
    {
      id: "r-silo",
      kind: "series",
      title: "Silo",
      work: "show-silo",
      episodes: "all",
      channel: "any",
      before: 1,
      after: 5,
      keep: "all",
      priority: "normal",
      by: "simon",
      library: "TV Shows",
    },
    {
      id: "r-stick",
      kind: "series",
      title: "Stick",
      work: "show-stick",
      episodes: "new",
      channel: "pilot",
      before: 0,
      after: 2,
      keep: "all",
      priority: "normal",
      by: "simon",
      library: "TV Shows",
    },
    {
      id: "r-harbor",
      kind: "series",
      title: "Harbor Patrol",
      episodes: "new",
      channel: "kbsh",
      before: 0,
      after: 0,
      keep: "watched",
      priority: "normal",
      by: "simon",
      library: "TV Shows",
    },
    {
      id: "r-desk",
      kind: "series",
      title: "The Night Desk",
      episodes: "all",
      channel: "drama",
      before: 0,
      after: 2,
      keep: "latest",
      keepN: 5,
      priority: "normal",
      by: "simon",
      library: "TV Shows",
    },
    {
      id: "r-lasso",
      kind: "series",
      title: "Ted Lasso",
      work: "show-ted-lasso",
      episodes: "all",
      channel: "pilot",
      before: 0,
      after: 0,
      keep: "latest",
      keepN: 5,
      priority: "low",
      by: "priya",
      library: "TV Shows",
    },
    {
      id: "r-football",
      kind: "program",
      title: "Football: Rovers v Albion",
      channel: "field1",
      before: 5,
      after: 30,
      keep: "watched",
      priority: "high",
      by: "alex",
      library: "TV Shows",
    },
    {
      id: "r-beast",
      kind: "movie",
      title: "Heart of the Beast",
      work: "film-6808370288",
      channel: "any",
      before: 2,
      after: 10,
      keep: "all",
      priority: "normal",
      by: "simon",
      library: "Movies",
    },
  ];
  // What ended in the last 30 days: recorded (a copy of its work now), missed or failed, the latest first. Days back from today.
  const RECORDED = [
    {
      id: "d-silo-6",
      title: "Silo",
      line: "S2 E6 · Barricades",
      ch: "drama",
      d: -1,
      at: 1260,
      len: 60,
      state: "recorded",
      size: "2.4 GB",
      href: "#title/show-silo/season-2/episode-6",
      // Its library episode: a finished recording offers the same Download menu.
      key: "show-silo/2/6",
      by: "simon",
    },
    {
      id: "d-harbor",
      title: "Harbor Patrol",
      line: "S3 E7 · Undertow",
      ch: "kbsh",
      d: -1,
      at: 1200,
      len: 60,
      state: "recorded",
      size: "1.9 GB",
      gaps: true,
      by: "simon",
    },
    {
      id: "d-desk",
      title: "The Night Desk",
      line: "S1 E2 · Deadline",
      ch: "drama",
      d: -2,
      at: 1080,
      len: 60,
      state: "missed",
      why: "No connection was free when it started.",
      by: "simon",
    },
    {
      id: "d-football",
      title: "Football: Rovers v Town",
      line: "Premier Cup",
      ch: "field1",
      d: -3,
      at: 1140,
      len: 120,
      state: "recorded",
      size: "5.2 GB",
      by: "alex",
    },
    {
      id: "d-beast",
      title: "Night Train",
      line: "2019",
      ch: "cin1",
      d: -4,
      at: 1290,
      len: 110,
      state: "failed",
      why: "The recordings folder can’t be written to.",
      by: "simon",
    },
  ];
  const ruleById = (id) => RULES.find((r) => r.id === id);
  const PRI = { low: "Low", normal: "Normal", high: "High" };
  const nameOf = (id) => sampleProfiles?.[id]?.name || id[0].toUpperCase() + id.slice(1);
  const mine = (r) => r.by === mock.profile.id;
  // Members see their own rules, and others' recordings only as the reason for a conflict.
  const seesRule = (r) => mock.admin || mine(r);
  // Every airing a rule records in the guide's days, by day and time.
  function scheduled() {
    const out = [];
    for (let d = 0; d < 7; d++)
      for (const c of CH)
        for (const p of programs(c, d)) {
          if (d === 0 && p.at + p.len < NOW) continue;
          if (S.skipped[p.id]) continue;
          // The program's own rule stays (a conflict is worked out from it, and a moved airing drops only it); every made rule that matches joins it.
          const own = p.rule && !movedOff(p) ? ruleById(p.rule) : null,
            now = d === 0 && p.at <= NOW && NOW < p.at + p.len;
          if (own) out.push({ p, r: own, c, d, now });
          RULES.filter((r) => r.made && r !== own && matchesRule(r, p)).forEach((r) => out.push({ p, r, c, d, now }));
        }
    // What Record was chosen on, as a rule of one: the profile's own. (Record series makes a rule.)
    for (const id of Object.keys(S.recording)) {
      const p = progById(id);
      if (!p || (p.day === 0 && p.at + p.len < NOW) || out.some((x) => x.p === p && seesRule(x.r))) continue;
      const r = {
        id: "one-" + id,
        kind: "program",
        episodes: "all",
        title: p.title,
        channel: p.ch,
        before: 0,
        after: 2,
        keep: "all",
        priority: "normal",
        by: mock.profile.id,
        library: "TV Shows",
      };
      out.push({ p, r, c: chById(p.ch), d: p.day, now: p.day === 0 && p.at <= NOW && NOW < p.at + p.len });
    }
    // Ted Lasso's moved airing, once its fix was chosen.
    if (S.fixed === "airing") {
      const p = progById("pilot-3-late");
      if (p) out.push({ p, r: ruleById("r-lasso"), c: chById("pilot"), d: 3, moved: true });
    }
    // By when the recording starts, early padding included: that's the time the list shows.
    return out.sort((a, b) => a.d - b.d || a.p.at - (a.r.before || 0) - (b.p.at - (b.r.before || 0)));
  }
  // The conflict: Thursday at 9 PM, three recordings for Northwind IPTV's two connections.
  function conflict() {
    // Another airing removes the clash; a raised priority only moves who is missed.
    if (S.fixed === "airing") return null;
    const list = scheduled().filter((x) => x.d === 2 && ["r-lasso", "r-desk", "r-football"].includes(x.r.id));
    if (list.length < 3) return null;
    const order = { high: 0, normal: 1, low: 2 };
    list.sort((a, b) => order[a.r.priority] - order[b.r.priority] || a.p.at - b.p.at);
    return { day: 2, at: 1260, provider: PROVIDERS[0], list, missed: list[list.length - 1] };
  }

  /* ---------- State ---------- */

  const S = {
    day: 0,
    group: "all",
    find: "",
    favorites: new Set(["seven", "cin1", "drama"]),
    recent: ["field1", "world"],
    skipped: {},
    fixed: null,
    flash: "",
    noProviders: false,
    guideOut: false,
    recording: {}, // program id → 'program', a one-off from the player and the detail (Record series makes a rule)
    focusProgram: null,
    // A large lineup (the mockup's control): 'off', 'chosen' or 'all'; the groups this profile pinned.
    big: "off",
    pinned: [],
    chShown: 60, // the channel grid's page: 60 more at a time
  };
  const CH_PAGE = 60;
  // ?big=chosen or ?big=all turns the large lineup on from the address, for screenshots.
  {
    const b = new URLSearchParams(location.search).get("big");
    if (b === "chosen" || b === "all") {
      S.big = b;
      S.group = "start";
    }
  }
  // What a profile may watch: Kids sees only the Kids group, and doesn't record (household.js's limits).
  const limits = () => {
    const H = window.boshHousehold,
      prof = H?.profiles?.[mock.profile.id];
    // The profile's own limits within its main profile's (household.js effective).
    const l =
      prof && prof.role !== "admin" && prof.role !== "owner" ? H.effective?.(mock.profile.id) || prof.limits : null;
    if (l) {
      // Groups that are gone (the large lineup turned off, a group hidden) drop out; none left is no Live TV.
      const exists = (g) =>
        GROUPS.includes(g) || (isBig() && BIG.byName.has(g) && (S.big === "all" || BIG.shown.has(g)));
      const groups = l.liveGroups === "all" || !l.liveGroups ? null : l.liveGroups.filter(exists);
      const none = !!groups && !groups.length;
      return { live: l.live !== false && !none, groups, record: l.record !== false && !none };
    }
    return mock.profile.id === "kids"
      ? { live: true, groups: ["Kids"], record: false }
      : mock.profile.id === "theo"
        ? { live: false, groups: null, record: false }
        : { live: true, groups: null, record: true };
  };
  // With a large lineup on, its shown groups and their channels follow the server's own.
  const isBig = () => S.big !== "off";
  const visibleChannels = () => {
    const g = limits().groups;
    const all = isBig() ? CH.concat(BIG.visible()) : CH;
    return g ? all.filter((c) => g.includes(c.group)) : all;
  };
  const visibleGroups = () => {
    const g = limits().groups;
    return GROUPS.filter((x) => CH.some((c) => c.group === x))
      .concat(isBig() ? BIG.visibleGroupNames() : [])
      .filter((x) => !g || g.includes(x));
  };
  // Past a dozen groups the row of pills gives way to Groups, a picker: 2,000 groups don't fit in a row.
  const manyGroups = () => visibleGroups().length > 12;
  // A provider's region prefix ("UK| Sport") is shown as a tag beside the group's own name.
  // A country written two ways ("US| Sport", "USA| Sport") is one region, by the shortest; a group's tag is its own.
  const groupCode = (g) => (/^([A-Z]{2,3})\| /.exec(g) || [])[1] || "";
  const regionCode = (g) => (groupCode(g) === "USA" ? "US" : groupCode(g));
  const groupLabel = (g) => g.replace(/^[A-Z]{2,3}\| /, "");
  // Whether another of `list` has `g`'s own name.
  const groupAlike = (g, list) => list.filter((x) => groupLabel(x) === groupLabel(g)).length > 1;
  const regionName = (code) => BIG.regionOf(code)?.name || "";
  const groupPlain = (g) => (groupCode(g) ? `${groupLabel(g)} (${groupCode(g)})` : g);
  const groupTag = (g) =>
    `${regionCode(g) ? `<span class="lv-region" title="${esc(regionName(regionCode(g)))}">${groupCode(g)}</span>` : ""}${esc(groupLabel(g))}`;
  // Where a profile starts: the groups it pinned, else the ones its administrators picked.
  const PIN_MAX = 8;
  const startGroups = () => {
    const vg = new Set(visibleGroups());
    return (S.pinned.length ? S.pinned : BIG.picks).filter((g) => vg.has(g));
  };

  // The sidebar's entry, after My List, for profiles that watch Live TV,
  // once there's a lineup; administrators set it up from Settings.
  window.boshLiveNav = () => {
    if (!limits().live) return "";
    if (S.noProviders || !visibleGroups().length) return "";
    return `<a href="#live" data-destination="live"><svg aria-hidden="true" viewBox="0 0 24 24"><path d="${I.live}"/></svg><span class="rail-name">Live TV</span></a>`;
  };

  /* ---------- Pieces ---------- */

  // The logo fitted whole on the neutral plate, whatever its shape; the initials on a tone where there's none.
  const logo = (c, cls = "") =>
    LOGOS[c.id]
      ? `<span class="lv-logo has-art${PLATE[c.id] ? " plate-" + PLATE[c.id] : ""}${c.offline ? " is-off" : ""} ${cls}" aria-hidden="true"><img${BOX[c.id] ? ` class="is-box" style="--ratio:${BOX[c.id]}"` : ""} src="${LOGOS[c.id]}" alt=""></span>`
      : `<span class="lv-logo tone-${c.tone}${c.offline ? " is-off" : ""} ${cls}" aria-hidden="true">${esc(c.mono)}</span>`;
  // Twins: the names shown in more than one region (no region counts as one), over what this profile
  // sees; worked out again only when that changes (the lineup, the profile, its groups).
  let twinMemo = null,
    twinFor = "";
  const twinNames = () => {
    const key = `${S.big}|${mock.profile.id}|${(limits().groups || []).join("\n")}`;
    if (twinMemo && twinFor === key) return twinMemo;
    const regions = new Map();
    for (const c of visibleChannels()) regions.set(c.name, (regions.get(c.name) || new Set()).add(c.region || ""));
    twinMemo = new Set([...regions].filter(([, r]) => r.size > 1).map(([n]) => n));
    twinFor = key;
    return twinMemo;
  };
  const isTwin = (c) => !!c.region && twinNames().has(c.name);
  // A twin's region, as a tag beside its name.
  const twinTag = (c) =>
    isTwin(c) ? `<span class="lv-region" title="${esc(regionName(c.region))}">${esc(c.region)}</span>` : "";
  // Its name as it's said: a twin's with its region, as its twin has the name too.
  const spoken = (c) => esc(c.name) + (isTwin(c) ? `, ${esc(regionName(c.region))}` : "");
  const recMark = (label = "Recording") => `<span class="lv-rec"><i aria-hidden="true"></i>${label}</span>`;
  // A program records when its rule still exists and the profile may see it (a member sees only their own), or when Record was chosen on it.
  // With another airing chosen, Thursday's Ted Lasso isn't recorded and the late one is.
  const movedOff = (p) => S.fixed === "airing" && p.conflict && p.rule === "r-lasso";
  // A rule made in the mockup (Record series, or a movie at any airing) has no
  // programs of its own: it records the airings that match it.
  const matchesRule = (r, p) => {
    if (r.channel !== "any" && r.channel !== p.ch) return false;
    if (r.kind === "movie") return p.work?.kind === "film" && p.work.id === r.work;
    if (r.episodes === "new" && !p.fresh) return false;
    return r.work ? p.work?.kind === "episode" && p.work.show === r.work : !p.work && p.title === r.title;
  };
  // The viewer's own made rule first, then one they may see.
  const madeRuleOf = (p) => {
    const m = RULES.filter((r) => r.made && matchesRule(r, p));
    return m.find(mine) || m.find(seesRule) || m[0] || null;
  };
  // The rule a program records by: its own, unless the viewer can't see it (or it was stopped) and a made rule of theirs matches.
  const ruleFor = (p) => {
    const own = p.rule && ruleById(p.rule);
    return own && seesRule(own) ? own : madeRuleOf(p) || own || null;
  };
  // Record series (or a movie at any airing) on a program: a rule of the profile's own.
  function makeRule(p, kind, o = {}) {
    const w = p.work;
    // One made rule per profile and work (or title): making it again keeps the rule, with any newer choices.
    const key = w?.kind === "episode" ? w.show : w?.kind === "film" ? w.id : p.title.toLowerCase().replace(/\W+/g, "-");
    const id = `r-made-${mock.profile.id}-${kind}-${key}`,
      had = ruleById(id);
    const r = {
      id,
      made: true,
      kind,
      title: w?.kind === "episode" ? showOf(w.show)?.title || p.title : p.title,
      work: w?.kind === "episode" ? w.show : w?.kind === "film" ? w.id : undefined,
      episodes: "all",
      channel: "any",
      before: 0,
      after: 2,
      keep: "all",
      keepN: 5,
      priority: "normal",
      by: mock.profile.id,
      library: w?.kind === "film" ? "Movies" : "TV Shows",
      ...o,
    };
    if (had) Object.assign(had, o);
    else RULES.push(r);
    delete S.recording[p.id];
    return { rule: had || r, existed: !!had };
  }
  const ruleOf = (p) =>
    movedOff(p) ? madeRuleOf(p) : S.fixed === "airing" && p.id === "pilot-3-late" ? ruleById("r-lasso") : ruleFor(p);
  const isRecorded = (p) => !!(S.recording[p.id] || (ruleOf(p) && seesRule(ruleOf(p))));
  const recNow = (p) => isRecorded(p) && p.day === 0 && p.at <= NOW && NOW < p.at + p.len;
  const tags = (p) =>
    [p.fresh ? '<span class="lv-tag">New</span>' : "", p.live ? '<span class="lv-tag">Live</span>' : ""].join("");
  function head(current) {
    const lim = limits();
    const tabs = [
      ["#live", "Guide", "guide"],
      ["#live/channels", "Channels", "channels"],
    ].concat(lim.record ? [["#live/recordings", "Recordings", "recordings"]] : []);
    return `<div class="library-head lv-head"><div class="library-name"><svg aria-hidden="true" viewBox="0 0 24 24"><path d="${I.live}"/></svg><h1 tabindex="-1">Live TV</h1></div>
      <nav class="section-links" aria-label="Live TV">${tabs.map(([h, t, k]) => `<a href="${h}"${k === current ? ' aria-current="page"' : ""}>${t}</a>`).join("")}</nav></div>`;
  }
  // The groups as a row of pills: Favorites and Recently watched first, then the server's groups.
  function groupPills(where) {
    const lim = limits();
    if (manyGroups()) {
      // Groups first, so it's in reach on a phone; then where this profile starts, and the group chosen in Groups while it's chosen.
      const quick = [
        ["start", "Your channels"],
        ["favorites", "Favorites"],
        ["recent", "Recently watched"],
        ...startGroups().map((g) => [g, g]),
      ];
      if (!quick.some(([v]) => v === S.group))
        quick.splice(1, 0, [S.group, S.group === "all" ? "Every channel" : S.group]);
      const pill = ([v, t]) =>
        `<button type="button" class="lv-pill" data-lv-group="${esc(v)}" aria-pressed="${S.group === v}">${v === "favorites" ? filled("star") : ""}${v === t && v !== "all" ? groupTag(v) : esc(t)}</button>`;
      return `<div class="lv-groups lv-groups-many" role="group" aria-label="Show">
        <button type="button" class="lv-pill lv-pill-groups" data-lv-picker aria-haspopup="dialog">${icon("guide")}Groups<small>${visibleGroups().length.toLocaleString("en-US")}</small></button>
        ${quick.map(pill).join("")}</div>`;
    }
    const opts = [["all", "All channels"]]
      .concat(
        lim.groups
          ? []
          : [
              ["favorites", "Favorites"],
              ["recent", "Recently watched"],
            ],
      )
      .concat(visibleGroups().map((g) => [g, g]));
    if (lim.groups && lim.groups.length === 1) return "";
    return `<div class="lv-groups" role="group" aria-label="Show">${opts.map(([v, t]) => `<button type="button" class="lv-pill" data-lv-group="${esc(v)}" aria-pressed="${S.group === v}">${v === "favorites" ? filled("star") : ""}${esc(t)}</button>`).join("")}</div>`;
  }
  // The channels in view, as [heading, channels] sections in the group order.
  function sections() {
    const vis = visibleChannels();
    const find = S.find.trim().toLowerCase();
    const match = (c) => !find || c.name.toLowerCase().includes(find) || c.num.startsWith(find);
    const byNum = (a, b) => parseFloat(a.num) - parseFloat(b.num) || a.name.localeCompare(b.name);
    const fav = vis.filter((c) => S.favorites.has(c.id)).sort(byNum),
      recent = S.recent.map(chById).filter((c) => c && vis.includes(c));
    // A number typed is that channel first, then the ones it begins.
    if (find) return [["Found", vis.filter(match).sort((a, b) => (b.num === find) - (a.num === find) || byNum(a, b))]];
    if (S.group === "start") {
      const out = [];
      if (fav.length) out.push(["Favorites", fav]);
      if (recent.length) out.push(["Recently watched", recent]);
      for (const g of startGroups()) out.push([g, vis.filter((c) => c.group === g).sort(byNum)]);
      return out;
    }
    if (S.group === "all" && manyGroups()) return [["Every channel, by number", vis.slice().sort(byNum)]];
    if (S.group === "favorites") return [["Favorites", fav]];
    if (S.group === "recent") return [["Recently watched", recent]];
    if (S.group !== "all") return [[S.group, vis.filter((c) => c.group === S.group).sort(byNum)]];
    const out = [];
    if (!limits().groups) {
      if (fav.length) out.push(["Favorites", fav]);
      if (recent.length) out.push(["Recently watched", recent]);
    }
    for (const g of visibleGroups()) out.push([g, vis.filter((c) => c.group === g).sort(byNum)]);
    return out;
  }

  /* ---------- Groups: the picker ---------- */

  // Every group this profile sees, searchable, by region; the regions fill in when opened.
  // Choosing one shows it; pinning keeps it beside Favorites above the guide.
  function pickerDialog() {
    S.pickQ ??= "";
    dlg.classList.add("lv-picker-dlg");
    dlg.innerHTML = `<div class="lv-rule-head"><h2 id="lv-dlg-title">Groups</h2><button type="button" class="lv-dlg-x on-paper" data-lv-close aria-label="Close">${icon("close")}</button></div>
      <div class="lv-pick-find"><label class="lv-find">${icon("search")}<input type="search" placeholder="Find a group or a region" aria-label="Find a group or a region" value="${esc(S.pickQ)}" data-lv-pickq autofocus></label></div>
      <div class="lv-pick-body" data-lv-pick-body>${pickerBody()}</div>`;
  }
  const channelCounts = () => {
    const m = new Map();
    for (const c of visibleChannels()) m.set(c.group, (m.get(c.group) || 0) + 1);
    return m;
  };
  // In a region's list the region goes without saying, but where two groups in it have one name ("US| Sport" and
  // "USA| Sport"); in search results it's named, so thirty "Sport: Football" rows tell apart.
  function pickRow(g, count, where) {
    const on = S.pinned.includes(g),
      n = count.get(g) || 0,
      rc = regionCode(g);
    const chs = `${n.toLocaleString("en-US")} ${n === 1 ? "channel" : "channels"}`;
    return `<li class="lv-pick-row"><button type="button" class="lv-pick-go" data-lv-group="${esc(g)}" aria-current="${S.group === g}"><span class="lv-pick-name">${where === "region" ? esc(groupLabel(g)) : groupTag(g)}</span><small>${where === "find" && rc ? `${esc(regionName(rc))} · ${chs}` : chs}</small></button>
      <button type="button" class="lv-pin" data-lv-pin="${esc(g)}" aria-pressed="${on}" aria-label="${on ? "Unpin" : "Pin"} ${esc(groupPlain(g))}" title="${on ? "Unpin" : "Pin beside Favorites"}"${!on && S.pinned.length >= PIN_MAX ? ' aria-disabled="true"' : ""}>${icon("pin")}</button></li>`;
  }
  function pickerBody() {
    const q = S.pickQ.trim().toLowerCase();
    const groups = visibleGroups(),
      vis = visibleChannels(),
      count = channelCounts();
    const row = (g) => pickRow(g, count);
    if (q) {
      const hits = groups.filter(
        (g) => g.toLowerCase().includes(q) || regionName(regionCode(g)).toLowerCase().includes(q),
      );
      if (!hits.length)
        return `<p class="lv-pick-none">No group called “${esc(S.pickQ)}”. Try a region, or a kind of channel: Sport, News.</p>`;
      return `<p class="lv-pick-count" role="status">${hits.length.toLocaleString("en-US")} ${hits.length === 1 ? "group" : "groups"}</p><ul class="lv-pick-list">${hits
        .slice(0, 100)
        .map((g) => pickRow(g, count, "find"))
        .join(
          "",
        )}</ul>${hits.length > 100 ? `<p class="lv-pick-more">The first 100. Type more of the name to narrow it.</p>` : ""}`;
    }
    const mine = [
      ["start", "Your channels", "Favorites, recent and pinned"],
      ["favorites", "Favorites", `${S.favorites.size} ${S.favorites.size === 1 ? "channel" : "channels"}`],
      // On phones the pills give way to the toolbar: Recently watched is reached here.
      ["recent", "Recently watched", `${S.recent.length} ${S.recent.length === 1 ? "channel" : "channels"}`],
      ["all", "Every channel", `${vis.length.toLocaleString("en-US")}, by number`],
    ];
    const top = `<ul class="lv-pick-list">${mine.map(([v, t, sub]) => `<li class="lv-pick-row"><button type="button" class="lv-pick-go" data-lv-group="${v}" aria-current="${S.group === v}"><span class="lv-pick-name">${v === "favorites" ? filled("star") : ""}${t}</span><small>${sub}</small></button></li>`).join("")}</ul>`;
    const pins = S.pinned.filter((g) => groups.includes(g));
    const pinned = `<h3 class="lv-pick-h">Pinned <small>${pins.length} of ${PIN_MAX}</small></h3>${pins.length ? `<ul class="lv-pick-list">${pins.map(row).join("")}</ul>` : `<p class="lv-pick-hint">Pin the groups you come back to. They sit beside Favorites, above the guide${BIG.picks.length ? `, in place of the ${BIG.picks.length} your administrator picked` : ""}.</p>`}`;
    // The server's own groups and the ones with no region, then each region: this server's country first.
    const own = groups.filter((g) => !regionCode(g));
    const codes = [...new Set(groups.map(regionCode).filter(Boolean))].sort(
      (a, b) => (b === "US") - (a === "US") || regionName(a).localeCompare(regionName(b)),
    );
    const region = (code) => {
      const gs = groups.filter((g) => regionCode(g) === code);
      const ch = gs.reduce((a, g) => a + (count.get(g) || 0), 0);
      return `<li><details class="lv-pick-region" data-lv-region="${code}"><summary><span class="lv-region">${code}</span><span class="lv-pick-rname">${esc(regionName(code))}</span><small>${gs.length} ${gs.length === 1 ? "group" : "groups"} · ${ch.toLocaleString("en-US")} channels</small>${icon("down", "lv-pick-chev")}</summary><ul class="lv-pick-list" data-lv-region-list="${code}"></ul></details></li>`;
    };
    return `${top}${pinned}
      ${own.length ? `<h3 class="lv-pick-h">No region <small>${own.length}</small></h3><ul class="lv-pick-list">${own.map(row).join("")}</ul>` : ""}
      <h3 class="lv-pick-h">By region <small>${codes.length}</small></h3><ul class="lv-pick-regions">${codes.map(region).join("")}</ul>`;
  }
  // A region's groups are drawn when it opens.
  function fillRegion(d) {
    const list = d.querySelector("[data-lv-region-list]");
    if (list.children.length) return;
    const code = d.dataset.lvRegion,
      count = channelCounts();
    const own = visibleGroups().filter((g) => regionCode(g) === code);
    list.innerHTML = own.map((g) => pickRow(g, count, groupAlike(g, own) ? "tagged" : "region")).join("");
  }
  // Pinning redraws the picker in place (its open countries, its scroll, the same button) and the page under it.
  function repick(focusPin, inRegion) {
    const body = dlg.querySelector("[data-lv-pick-body]");
    if (!body) return;
    const open = [...body.querySelectorAll("details[open]")].map((d) => d.dataset.lvRegion),
      y = dlg.scrollTop;
    body.innerHTML = pickerBody();
    for (const code of open) {
      const d = body.querySelector(`details[data-lv-region="${code}"]`);
      if (d) {
        d.open = true;
        fillRegion(d);
      }
    }
    dlg.scrollTop = y;
    const scope = inRegion ? body.querySelector(`details[data-lv-region="${inRegion}"]`) : body;
    (scope?.querySelector(`[data-lv-pin="${CSS.escape(focusPin)}"]`) || dlg.querySelector("[data-lv-pickq]"))?.focus({
      preventScroll: true,
    });
    if (view.querySelector("[data-lv-guide]")) refreshUnder();
    else if (location.hash.startsWith("#live/channels")) view.innerHTML = channelsPage();
  }

  // A first look at a large lineup, for a profile with no favorites, nothing watched and nothing pinned.
  // `typing`: whether a number can be typed where it shows (the guide; the
  // channel grid once it's built there, when the line says so again).
  function startPanel(typing) {
    const vis = visibleChannels();
    const popular = [
      "field1",
      "seven",
      BIG.visible().find((c) => c.group === "US| Sport")?.id,
      BIG.visible().find((c) => c.group === "UK| News")?.id,
    ]
      .map(chById)
      .filter((c) => c && vis.includes(c));
    return `<section class="lv-start" aria-labelledby="lv-start-h">
      <div class="lv-start-text"><h2 id="lv-start-h">${vis.length.toLocaleString("en-US")} channels. Here’s a start.</h2>
        <p>Below are the groups your administrator picked. Star a channel and it’s first here next time. Pin a group you come back to.${typing ? " Know its number? Type it." : ""}</p>
        <div class="lv-start-ways"><button type="button" class="lv-btn secondary" data-lv-picker>${icon("guide")}Browse ${visibleGroups().length.toLocaleString("en-US")} groups</button></div></div>
      ${
        popular.length
          ? `<div class="lv-start-pop"><h3>Watched most in your home this week</h3><ul>${popular
              .map((c) => {
                const p = onNow(c);
                return `<li><a href="#live/watch/${c.id}">${logo(c)}<span><b>${namesLine([`${c.num} `, { html: twinTag(c) }, named(c.name)])}</b>${unseen(c.offline && "Offline")} <small dir="auto">${p ? esc(p.title) : "No guide"}</small></span></a></li>`;
              })
              .join("")}</ul></div>`
          : ""
      }
    </section>`;
  }

  /* ---------- The guide ---------- */

  const isPhone = () => matchMedia("(max-width: 680px)").matches;
  // The way a name is written, by its first letter, as dir="auto" says it: for where the styles must know too.
  const RTL = /[\u200f\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc\u{10800}-\u{10fff}\u{1e800}-\u{1efff}]/u;
  const FIRST_LETTER = /[\p{L}\u200e\u200f\u061c]/u;
  const directionOf = (name) => (RTL.test(FIRST_LETTER.exec(name)?.[0] ?? "") ? "rtl" : "ltr");
  // A line of times, numbers and names, given apart. With a name written right to left it keeps its order, and that
  // name is cut at its own end; any other line is plain text. One that wraps is never cut.
  const namesLine = (parts, wraps) => {
    const turned = (part) => part.name && RTL.test(part.text);
    const cut = !wraps && parts.some(turned);
    const line = parts.map((part) => {
      const html = part.html ?? esc(part.text ?? part);
      if (turned(part)) return cut ? `<span dir="auto">${html}</span>` : `<bdi>${html}</bdi>`;
      return cut ? `<span>${html}</span>` : html;
    });
    return cut ? `<span class="lv-names">${line.join("")}</span>` : line.join("");
  };
  const named = (text) => ({ text, name: true });
  // A program's line, its episode's name apart: "S2 E6 · The Long Night".
  const linedUp = (line) => {
    const [, code, name] = /^(S\d+ E\d+ · )(.+)$/.exec(line || "") || [];
    return name ? [code, named(name)] : line ? [line] : [];
  };
  const channelled = (c) => [`${c.num} `, named(c.name)];
  // What's there, with a dot between.
  const dotted = (...groups) => groups.filter((g) => g?.length).flatMap((g, i) => (i ? [" · ", ...g] : g));
  // Phones 5px a minute: a half hour holds a two-line title.
  const PPM = () => (isPhone() ? 5 : window.boshTV?.on ? 6 : 5.2);
  // Under this width a program has no room for words (12 minutes on a phone).
  const SHORT_PX = 56;
  let clashP = null;
  function guidePage() {
    const d = S.day,
      ppm = PPM(),
      width = (TO - FROM) * ppm;
    // The clash outline, worked out once a render, and only for a profile that sees the missed rule.
    const k = limits().record ? conflict() : null;
    clashP = k && seesRule(k.missed.r) ? k.missed.p : null;
    const secs = sections();
    const ticks = [];
    // A half hour's mark gives way to the now flag when they'd touch.
    for (let t = FROM; t < TO; t += 30)
      ticks.push(
        `<span class="lv-tick" style="left:${(t - FROM) * ppm}px">${S.day === 0 && NOW - t >= 0 && NOW - t < 20 ? "" : clock(t).replace(":00", "")}</span>`,
      );
    const nowX = (NOW - FROM) * ppm;
    const lapsed = S.guideOut && visibleChannels().some((c) => c.guide === "sd");
    // Past VIRTUAL_OVER rows only what's in view is drawn (fillWindow), from this flat list of headings and channels.
    const flat = [];
    let total = 0;
    for (const [name, list] of secs) {
      flat.push({ head: name, n: list.length });
      if (!list.length) flat.push({ none: name });
      for (const c of list) flat.push({ c, ri: total++ });
    }
    V = total > VIRTUAL_OVER ? { flat, d, ppm, width, i0: -1, i1: -1 } : null;
    let rowIndex = 0;
    const rows = V
      ? '<div class="lv-vwin" data-lv-vwin></div>'
      : secs
          .map(
            ([name, list]) => `<div class="lv-sect" role="rowgroup" aria-label="${esc(name)}">
        ${sectHead(name, list.length)}
        ${list.length ? list.map((c) => guideRow(c, d, ppm, width, rowIndex++)).join("") : sectNone(name)}</div>`,
          )
          .join("");
    const empty = !!S.find.trim() && !secs.some(([, l]) => l.length);
    const first =
      isBig() &&
      manyGroups() &&
      S.group === "start" &&
      !S.find &&
      !S.favorites.size &&
      !S.recent.length &&
      !S.pinned.length;
    return `${head("guide")}
      ${lapsed ? (mock.admin ? `<div class="notice-row"><div class="lv-notice caution">${icon("alert")}<div><p><strong>The guide for your antenna channels ends tonight at 10:00 PM.</strong> Schedules Direct says the account has lapsed. Renew it with them, then fetch again.</p><a class="lv-btn secondary small" href="#settings/live-tv/guides">Guides</a></div></div></div>` : "") : ""}
      <div class="lv-controls">
      <div class="lv-bar">
        <div class="lv-day" role="group" aria-label="Day">
          <button type="button" class="lv-icon-btn" data-lv-day="${d - 1}" aria-label="Earlier day"${d === 0 ? ' aria-disabled="true"' : ""}>${icon("left")}</button>
          <span class="lv-day-name" aria-live="polite"><strong>${dayLabel(d)}</strong><small>${dayShort.format(dayDates[d])}</small></span>
          <button type="button" class="lv-icon-btn" data-lv-day="${d + 1}" aria-label="Next day"${d === 6 ? ' aria-disabled="true"' : ""}>${icon("right")}</button>
        </div>
        <button type="button" class="lv-btn secondary small lv-now" data-lv-now>${icon("clock")}Now</button>
        <label class="lv-find">${icon("search")}<input type="search" placeholder="Find a channel" aria-label="Find a channel by name or number" value="${esc(S.find)}" data-lv-find></label>
      </div>
      ${groupPills("guide")}
      ${toolbar(d)}
      </div>
      ${first ? startPanel(true) : ""}
      ${
        empty
          ? `<div class="empty-state lv-empty">${icon("search")}<h2>No channel called “${esc(S.find)}”</h2><p>Try its number, or part of its name.</p><button type="button" data-lv-clear>Show every channel</button></div>`
          : `<div class="lv-guide" style="--ppm:${ppm}px;--w:${width}px" data-lv-guide>
        <div class="lv-selection" aria-hidden="true"></div>
        <div class="lv-guide-scroll" tabindex="-1">
          <div class="lv-times" aria-hidden="true"><span class="lv-corner">${dayLabel(d)}</span><div class="lv-ticks" style="width:${width}px">${ticks.join("")}${d === 0 ? `<span class="lv-now-flag" style="left:${nowX}px">${clock(NOW)}</span>` : ""}</div></div>
          <div class="lv-rows" role="grid" aria-label="Guide, ${dayLong(d)}" aria-rowcount="${total}">${rows}
            ${d === 0 ? `<span class="lv-now-line" style="left:calc(var(--chw) + ${nowX}px)" aria-hidden="true"></span>` : ""}</div>
          <p class="lv-guide-foot is-inside">${visibleChannels().length.toLocaleString("en-US")} channels · the guide reaches ${dayName.format(dayDates[6])} · times are this device’s${limits().groups ? ` · ${esc(mock.profile.name)} sees ${limits().groups.join(" and ")}` : ""}</p>
        </div>
      </div>
      <p class="lv-guide-foot">${visibleChannels().length.toLocaleString("en-US")} channels · the guide reaches ${dayName.format(dayDates[6])} · times are this device’s${limits().groups ? ` · ${esc(mock.profile.name)} sees ${limits().groups.join(" and ")}` : ""}</p>`
      }`;
  }
  // Phones and short windows: the guide's controls in one row. The group and the day are menus; Find
  // opens over the row. The full controls above stay for the desk and the TV.
  function groupName() {
    if (S.group === "start") return "Your channels";
    if (S.group === "all") return manyGroups() ? "Every channel" : "All channels";
    if (S.group === "favorites") return "Favorites";
    if (S.group === "recent") return "Recently watched";
    return groupLabel(S.group);
  }
  function toolbar(d) {
    const lim = limits();
    const oneGroup = !manyGroups() && lim.groups && lim.groups.length === 1;
    const finding = S.finding || !!S.find;
    // A phone on its side has no room for the head: the tabs lead the row.
    const tabs = head("guide")
      .match(/<nav class="section-links"[^]*?<\/nav>/)[0]
      .replace('class="section-links"', 'class="section-links lv-tabs-short"');
    return `<div class="lv-tbar${finding ? " is-finding" : ""}" role="group" aria-label="Guide controls">${tabs}
      ${
        finding
          ? `<label class="lv-find lv-tbar-find">${icon("search")}<input type="search" placeholder="Find a channel" aria-label="Find a channel by name or number" value="${esc(S.find)}" data-lv-find inputmode="search"></label>
        <button type="button" class="lv-btn quiet small" data-lv-find-done>Done</button>`
          : `${oneGroup ? "" : `<button type="button" class="lv-tbar-btn lv-tbar-group" ${manyGroups() ? "data-lv-picker" : "data-lv-groupmenu"} aria-haspopup="dialog"><span class="lv-tbar-k">Show</span><span class="lv-tbar-v">${S.group === "favorites" ? filled("star") : ""}${manyGroups() && regionCode(S.group) ? groupTag(S.group) : esc(groupName())}</span>${icon("down", "lv-tbar-chev")}</button>`}
        <button type="button" class="lv-tbar-btn lv-tbar-day" data-lv-daymenu aria-haspopup="dialog" aria-label="Day: ${dayLong(d)}"><span class="lv-tbar-v">${dayLabel(d)}</span>${icon("down", "lv-tbar-chev")}</button>
        <button type="button" class="lv-btn secondary small lv-now" data-lv-now>${icon("clock")}Now</button>
        <button type="button" class="lv-icon-btn lv-tbar-findbtn" data-lv-find-open aria-label="Find a channel">${icon("search")}</button>`
      }</div>`;
  }
  // A menu as a sheet (a dialog on the desk): the rows, the chosen one checked.
  function menuDialog(title, rows) {
    dlg.classList.add("lv-menu-dlg");
    dlg.innerHTML = `<div class="lv-rule-head"><h2 id="lv-dlg-title">${title}</h2><button type="button" class="lv-dlg-x on-paper" data-lv-close aria-label="Close">${icon("close")}</button></div>
      <ul class="lv-menu-list">${rows.join("")}</ul>`;
    openDialog();
    (dlg.querySelector('[aria-current="true"]') || dlg.querySelector(".lv-menu-row"))?.focus();
  }
  const menuRow = (attrs, main, sub, chosen) =>
    `<li><button type="button" class="lv-menu-row" ${attrs}${chosen ? ' aria-current="true"' : ""}><span><strong>${main}</strong>${sub ? `<small>${sub}</small>` : ""}</span>${chosen ? icon("check", "lv-menu-check") : ""}</button></li>`;
  function dayMenu() {
    menuDialog(
      "Day",
      dayDates.map((dt, i) => menuRow(`data-lv-day="${i}"`, dayLabel(i), dayShort.format(dt), i === S.day)),
    );
  }
  function groupMenu() {
    const lim = limits();
    const opts = [["all", "All channels"]]
      .concat(
        lim.groups
          ? []
          : [
              ["favorites", "Favorites"],
              ["recent", "Recently watched"],
            ],
      )
      .concat(visibleGroups().map((g) => [g, g]));
    menuDialog(
      "Show",
      opts.map(([v, t]) => {
        const n =
          v === "all"
            ? visibleChannels().length
            : v === "favorites"
              ? S.favorites.size
              : v === "recent"
                ? S.recent.length
                : visibleChannels().filter((c) => c.group === v).length;
        return menuRow(
          `data-lv-group="${esc(v)}"`,
          `${v === "favorites" ? filled("star") : ""}${esc(t)}`,
          `${n} ${n === 1 ? "channel" : "channels"}`,
          S.group === v,
        );
      }),
    );
  }
  // A run of short programs: each one, opening its detail.
  function runMenu(ids, ch) {
    const ps = ids.map(progById).filter(Boolean);
    const c = chById(ch);
    menuDialog(
      `${span(Math.max(ps[0].at, FROM), Math.min(ps[ps.length - 1].at + ps[ps.length - 1].len, TO))} on ${esc(c.name)}`,
      ps.map((p) =>
        menuRow(
          `data-lv-program="${p.id}"`,
          esc(p.title),
          `${span(p.at, p.at + p.len)} · ${mins(p.len)}${d0now(p) ? " · on now" : ""}`,
          false,
        ),
      ),
    );
  }
  const d0now = (p) => p.day === 0 && p.at <= NOW && NOW < p.at + p.len;
  const sectHead = (name, n) =>
    `<div class="lv-sect-head" role="row"><div role="rowheader"><h2>${name === "Favorites" ? filled("star") : ""}${groupTag(name)}<small>${n.toLocaleString("en-US")}</small></h2></div></div>`;
  const sectNone = (name) =>
    `<p class="lv-sect-none">${name === "Favorites" ? "Star a channel to keep it here." : "None yet."}</p>`;
  const VIRTUAL_OVER = 120;
  // What the arrows stop at in a row: the channel, its star (not drawn on phones) and what's on.
  const guideStops = ".lv-chan-link, .lv-chan .lv-star, .lv-cell";
  // A guide cell's key, to find it again once redrawn: its program, a run's programs, or its channel.
  const cellKey = (el) =>
    el?.dataset?.lvProgram
      ? `[data-lv-program="${CSS.escape(el.dataset.lvProgram)}"]`
      : el?.dataset?.lvRun
        ? `[data-lv-run="${CSS.escape(el.dataset.lvRun)}"]`
        : el?.dataset?.lvWatch
          ? `.lv-chan-link[data-lv-watch="${CSS.escape(el.dataset.lvWatch)}"]`
          : el?.dataset?.lvStar
            ? `[data-lv-star="${CSS.escape(el.dataset.lvStar)}"]`
            : null;
  let V = null;
  // The rows in view, and six rows' worth either side; spacers above and below keep the scroll its full height.
  function vOffsets() {
    const o = [0];
    for (const x of V.flat) o.push(o[o.length - 1] + (x.head ? V.hh : x.none ? 44 : V.rh));
    V.off = o;
  }
  function fillWindow(force) {
    const g = view.querySelector("[data-lv-guide]"),
      win = g?.querySelector("[data-lv-vwin]");
    if (!V || !win) return false;
    const sc = g.querySelector(".lv-guide-scroll"),
      off = V.off,
      n = V.flat.length;
    const top = Math.max(0, sc.scrollTop - V.timesH),
      over = 6 * V.rh,
      y0 = top - over,
      y1 = top + sc.clientHeight + over;
    let lo = 0,
      hi = n;
    while (lo < hi) {
      const m = (lo + hi) >> 1;
      if (off[m + 1] <= y0) lo = m + 1;
      else hi = m;
    }
    let i1 = lo;
    while (i1 < n && off[i1] < y1) i1++;
    if (!force && V.i0 === lo && V.i1 === i1) return false;
    // Focus and the guide's one tab stop survive the redraw.
    const keyOf = cellKey;
    const act = document.activeElement,
      focusKey = win.contains(act) ? keyOf(act) : null;
    V.stop = keyOf(win.querySelector(`:is(${guideStops})[tabindex="0"]`)) || V.stop;
    V.i0 = lo;
    V.i1 = i1;
    win.innerHTML = `<div aria-hidden="true" style="height:${off[lo]}px"></div>${V.flat
      .slice(lo, i1)
      .map((x) =>
        x.head ? sectHead(x.head, x.n) : x.none ? sectNone(x.none) : guideRow(x.c, V.d, V.ppm, V.width, x.ri),
      )
      .join("")}<div aria-hidden="true" style="height:${off[n] - off[i1]}px"></div>`;
    const back = V.stop && win.querySelector(V.stop);
    (
      back ||
      win.querySelector(".lv-cell.is-now") ||
      win.querySelector(".lv-cell") ||
      win.querySelector(".lv-chan-link")
    )?.setAttribute("tabindex", "0");
    if (focusKey) win.querySelector(focusKey)?.focus({ preventScroll: true });
    return true;
  }
  function guideRow(c, d, ppm, width, i) {
    const list = programs(c, d);
    const fav = S.favorites.has(c.id);
    // Playing on a device for this profile: the channel cell names it, and what's on says so.
    const on = castOf(c.id);
    const cell = (p) => {
      const x = (Math.max(p.at, FROM) - FROM) * ppm,
        w = Math.max(2, (Math.min(p.at + p.len, TO) - Math.max(p.at, FROM)) * ppm - 2);
      const past = d === 0 && p.at + p.len <= NOW,
        now = d === 0 && p.at <= NOW && NOW < p.at + p.len;
      const wk = workOf(p),
        pct = now ? Math.round(((NOW - p.at) / p.len) * 100) : 0;
      const art =
        wk && w >= 240
          ? `<img class="lv-cell-art" src="${esc(wk.art)}" alt="" loading="lazy" onerror="this.remove()">`
          : "";
      const rec =
        isRecorded(p) && !past ? `<i class="lv-dot" title="${recNow(p) ? "Recording now" : "Will record"}"></i>` : "";
      // A phone's narrow cell has room for one mark: the channel beside it says it's casting.
      const marks =
        rec + (now && on !== null && !(rec && isPhone() && w + 2 < 120) ? icon("cast", "lv-cell-cast") : "");
      const rtl = directionOf(p.title) === "rtl";
      const line = progLine(p);
      const under = dotted([now ? `${p.at + p.len - NOW} min left` : clock(p.at)], w > 120 && linedUp(line));
      // Its words as shown, then what there's no room for.
      const label = [
        esc(p.title),
        esc(under.map((part) => part.text ?? part).join("")),
        p.fresh && "New",
        p.live && "Live",
        w <= 120 && esc(line),
        now && `at ${clock(p.at)}, on now`,
        isRecorded(p) && !past && (recNow(p) ? "recording now" : "will record"),
        now && on !== null && `playing on ${esc(devName(on))}`,
      ]
        .filter(Boolean)
        .join(", ");
      return `<button type="button" class="lv-cell${now ? " is-now" : ""}${now && on !== null ? " is-cast" : ""}${past ? " is-past" : ""}${clashP === p ? " is-clash" : ""}${rtl ? " is-rtl" : ""}" style="left:${x}px;width:${w}px" data-lv-program="${p.id}" tabindex="-1" aria-label="${label}" role="gridcell">
        ${art}<span class="lv-cell-clip"><span class="lv-cell-words"><span class="lv-cell-text"><strong dir="${directionOf(p.title)}">${marks ? `<span class="lv-cell-marked"><span class="lv-cell-marks">${marks}</span>${esc(p.title)}</span>` : esc(p.title)}</strong> <small>${namesLine(under)}</small></span> ${tags(p) && w > 100 && !isPhone() ? `<span class="lv-cell-tags">${tags(p)}</span>` : ""}</span></span>
        ${now ? `<span class="lv-cell-progress" style="width:${pct}%"></span>` : ""}</button>`;
    };
    // Programs too short for words: a run of two or more is one cell, "+3", that lists them;
    // one alone keeps its cell, marked, and opens as any program does.
    const run = (ps) => {
      const a = Math.max(ps[0].at, FROM),
        b = Math.min(ps[ps.length - 1].at + ps[ps.length - 1].len, TO);
      const x = (a - FROM) * ppm,
        w = (b - a) * ppm - 2;
      const now = d === 0 && a <= NOW && NOW < b,
        past = d === 0 && b <= NOW;
      const names = ps.map((p) => esc(p.title)).join(", ");
      const rec = !past && ps.some(isRecorded),
        clash = ps.includes(clashP),
        cast = now && on !== null;
      return `<button type="button" class="lv-cell lv-cell-run${now ? " is-now" : ""}${cast ? " is-cast" : ""}${past ? " is-past" : ""}${clash ? " is-clash" : ""}" style="left:${x}px;width:${w}px" data-lv-run="${ps.map((p) => p.id).join(" ")}" tabindex="-1" aria-label="+${ps.length} ${clock(a)}, ${ps.length} short programs, ${span(a, b)}: ${names}${now ? ", on now" : ""}${rec ? ", one records" : ""}${cast ? `, playing on ${esc(devName(on))}` : ""}" aria-haspopup="dialog" role="gridcell"><span class="lv-cell-words"><span class="lv-cell-text"><strong>${rec ? '<i class="lv-dot"></i>' : ""}${cast ? icon("cast", "lv-cell-cast") : ""}+${ps.length}</strong> <small>${clock(a)}</small></span></span>${now ? `<span class="lv-cell-progress" style="width:${Math.round(((NOW - a) / (b - a)) * 100)}%"></span>` : ""}</button>`;
    };
    const inView = list.filter((p) => p.at + p.len > FROM && p.at < TO);
    const short = (p) => (Math.min(p.at + p.len, TO) - Math.max(p.at, FROM)) * ppm < SHORT_PX;
    const drawn = [];
    // Everywhere: on the desk and the TV a few minutes' program is a sliver too.
    for (let i = 0; i < inView.length;) {
      let j = i;
      // A run is back to back: a gap (nothing listed) ends it.
      while (j < inView.length && short(inView[j]) && (j === i || inView[j].at <= inView[j - 1].at + inView[j - 1].len))
        j++;
      if (j - i >= 2) {
        drawn.push(run(inView.slice(i, j)));
        i = j;
      } else {
        // A narrow one (under 120px) gives its title the time line's room.
        const w = (Math.min(inView[i].at + inView[i].len, TO) - Math.max(inView[i].at, FROM)) * ppm;
        const p = inView[i],
          records = isRecorded(p) && !(d === 0 && p.at + p.len <= NOW);
        const extra = short(p) ? ` is-short${records ? " is-rec" : ""}` : isPhone() && w < 120 ? " is-narrow" : "";
        drawn.push(cell(inView[i]).replace('class="lv-cell', 'class="lv-cell' + extra));
        i++;
      }
    }
    const lastEnd = list.length ? Math.max(...list.map((p) => p.at + p.len)) : FROM;
    const runOut =
      c.guide === null
        ? `<span class="lv-noguide" style="left:0;width:${width - 2}px"><span class="lv-noguide-text">No guide for this channel<small>${mock.admin ? "Choose its guide channel in Settings → Live TV → Channels." : "Its programs aren’t listed."}</small></span></span>`
        : lastEnd < TO
          ? `<span class="lv-noguide is-end" style="left:${(lastEnd - FROM) * ppm}px;width:${(TO - lastEnd) * ppm - 2}px">The guide ends here<small>${mock.admin ? "Schedules Direct has lapsed" : "Nothing is listed yet"}</small></span>`
          : "";
    return `<div class="lv-row${c.offline ? " is-offline" : ""}" role="row" aria-rowindex="${i + 1}">
      <div class="lv-chan" role="rowheader">
        <a class="lv-chan-link" href="#live/watch/${c.id}" data-lv-watch="${c.id}" tabindex="-1" aria-label="${watchLabel(c)}"><span class="lv-chan-plate">${logo(c)}${c.offline ? `<i class="lv-off-badge">${icon("offline")}</i>` : ""}</span><span class="lv-chan-text"${isPhone() && !twinTag(c) ? ` dir="${directionOf(c.name)}"` : ""}><b>${esc(c.num)}<i> </i></b><span class="lv-chan-name">${twinTag(c)}<span dir="auto">${esc(c.name)}</span></span> ${c.offline ? '<small class="lv-off">Offline</small>' : on !== null ? `<small class="lv-oncast">${icon("cast")}<span>${esc(devName(on))}</span></small>` : ""}</span></a>
        <button type="button" class="lv-star" data-lv-star="${c.id}" aria-pressed="${fav}" aria-label="${fav ? "Remove" : "Add"} ${spoken(c)} ${fav ? "from" : "to"} Favorites" tabindex="-1">${fav ? filled("star") : icon("star")}</button>
      </div>
      <div class="lv-track">${drawn.join("")}${runOut}</div>
    </div>`;
  }
  // One stop in the tab order for the whole guide; the arrows move within it.
  // Where today's guide opens and where Now goes back to: the half hour at least 30 minutes before now;
  // on a phone the half hour at or before it, so what's on starts at the left with its title.
  const nowLeft = () => (Math.floor((NOW - (isPhone() ? 0 : 30)) / 30) * 30 - FROM) * PPM();
  // The guide's height on phones and short windows: one handler, for whichever guide is drawn.
  let fillGuide = () => {};
  addEventListener("resize", () => fillGuide());
  function mountGuide(focusId, keepX) {
    const g = view.querySelector("[data-lv-guide]");
    if (!g) return;
    const sc = g.querySelector(".lv-guide-scroll");
    // Phones and short windows: the guide takes the rest of the window, down to the bottom bar, so the
    // page itself doesn't scroll and the controls above stay put.
    fillGuide = () => {
      if (!sc.isConnected) return;
      if (!matchMedia("(max-width: 680px), (max-height: 500px)").matches || window.boshTV?.on) {
        sc.style.height = "";
        return;
      }
      const bar = matchMedia("(max-width: 680px)").matches ? document.querySelector(".rail")?.offsetHeight || 0 : 0;
      sc.style.height = Math.max(200, innerHeight - (sc.getBoundingClientRect().top + scrollY) - bar) + "px";
    };
    fillGuide();
    const nowX = (NOW - FROM) * PPM();
    // Today opens where Now goes back to (nowLeft), so what's on keeps its title; another day at 6 PM.
    const target = S.day === 0 ? nowLeft() : (18 * 60 - FROM) * PPM();
    sc.scrollLeft = keepX ?? target;
    // A section's heading spans what's in view, not the whole day.
    const flag = g.querySelector(".lv-now-flag");
    const placeClock = () => {
      if (!flag) return;
      const left = sc.scrollLeft,
        right = left + sc.clientWidth - flag.parentElement.offsetLeft;
      const half = flag.offsetWidth / 2;
      flag.style.visibility = nowX < left || nowX > right ? "hidden" : "";
      flag.style.left = Math.max(left + half, Math.min(right - half, nowX)) + "px";
    };
    const fit = () => {
      g.style.setProperty("--scw", sc.clientWidth + "px");
      placeClock();
    };
    fit();
    new ResizeObserver(fit).observe(sc);
    // A long list draws its window: measured once, so phones' and TVs' row heights count.
    if (V) {
      V.timesH = g.querySelector(".lv-times").offsetHeight;
      V.rh = parseFloat(getComputedStyle(g).getPropertyValue("--rowh")) || 64;
      V.hh = 36;
      vOffsets();
      fillWindow(true);
      const row = g.querySelector(".lv-vwin .lv-row"),
        hd = g.querySelector(".lv-vwin .lv-sect-head");
      if ((row && row.offsetHeight !== V.rh) || (hd && hd.offsetHeight !== V.hh)) {
        V.rh = row?.offsetHeight || V.rh;
        V.hh = hd?.offsetHeight || V.hh;
        vOffsets();
        fillWindow(true);
      }
      // A program asked for by its address: its channel's row is brought into the window first.
      const at = focusId ? V.flat.findIndex((x) => x.c?.id === focusId.split("-")[0]) : -1;
      if (at > 0) {
        sc.scrollTop = Math.max(0, V.off[at] - 2 * V.rh);
        fillWindow(true);
      }
    }
    // A program that began before the left edge keeps its title in view, as a TV guide's does: its words
    // are sticky (live.css), so scrolling needs only the rows drawn.
    let raf = 0;
    sc.addEventListener(
      "scroll",
      () => {
        cancelAnimationFrame(raf);
        raf = requestAnimationFrame(() => {
          placeClock();
          fillWindow();
        });
      },
      { passive: true },
    );
    const cells = [...g.querySelectorAll(".lv-cell, .lv-chan-link")];
    const first =
      (focusId && g.querySelector(`[data-lv-program="${focusId}"]`)) ||
      // A program folded into a run of short ones: the run.
      (focusId && g.querySelector(`[data-lv-run~="${focusId}"]`)) ||
      g.querySelector(".lv-cell.is-now") ||
      g.querySelector(".lv-cell:not(.is-past)") ||
      cells[0];
    g.querySelectorAll(`:is(${guideStops})[tabindex="0"]`).forEach((x) => {
      x.tabIndex = -1;
    });
    if (first) first.tabIndex = 0;
    if (isTV()) {
      const selection = g.querySelector(".lv-selection");
      const describe = (cell) => {
        const program = cell.dataset.lvProgram && progById(cell.dataset.lvProgram);
        selection.textContent = program
          ? program.title + " · " + span(program.at, program.at + program.len)
          : cell.matches(".lv-star")
            ? ""
            : cell.getAttribute("aria-label");
      };
      if (first) describe(first);
      g.addEventListener("focusin", (event) => {
        if (event.target.matches(guideStops)) describe(event.target);
      });
    }
    if (focusId && first) {
      first.focus({ preventScroll: true });
      first.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }
  // Keep a time on the guide, independent of scroll position and program length.
  let guideAnchor;
  function moveInGuide(from, key) {
    const g = from.closest("[data-lv-guide]");
    let row = from.closest(".lv-row"),
      rows = [...g.querySelectorAll(".lv-row")];
    // A long list draws the next rows itself when focus reaches the window's edge, then carries on from the same cell.
    const step = key === "ArrowDown" ? 1 : key === "ArrowUp" ? -1 : 0;
    if (V && step && !rows[rows.indexOf(row) + step]) {
      const sel = cellKey(from);
      const sc = g.querySelector(".lv-guide-scroll");
      sc.scrollTop += step * 4 * V.rh;
      fillWindow(true);
      from = (sel && g.querySelector(sel)) || from;
      row = from.closest(".lv-row");
      rows = [...g.querySelectorAll(".lv-row")];
    }
    const time =
      guideAnchor?.cell === from ? guideAnchor.time : from.matches(".is-now") ? NOW : FROM + from.offsetLeft / PPM();
    let to = null;
    if (key === "ArrowLeft" || key === "ArrowRight") {
      const here = [...row.querySelectorAll(guideStops)].filter((x) => x.offsetWidth);
      to = here[here.indexOf(from) + (key === "ArrowRight" ? 1 : -1)];
    } else if (key === "Home" || key === "End") {
      const here = [...row.querySelectorAll(guideStops)].filter((x) => x.offsetWidth);
      to = key === "Home" ? here[0] : here[here.length - 1];
    } else {
      const next = rows[rows.indexOf(row) + (key === "ArrowDown" ? 1 : -1)];
      if (!next) return false;
      if (from.matches(".lv-star")) to = next.querySelector(".lv-star");
      else if (from.matches(".lv-chan-link")) to = next.querySelector(".lv-chan-link");
      else {
        const cs = [...next.querySelectorAll(".lv-cell")];
        const x = (time - FROM) * PPM();
        to = cs.find((c) => c.offsetLeft + c.offsetWidth + 2 > x) || cs.at(-1) || next.querySelector(".lv-chan-link");
      }
    }
    if (!to) return false;
    g.querySelectorAll('[tabindex="0"]').forEach((x) => {
      if (x.matches(guideStops)) x.tabIndex = -1;
    });
    guideAnchor = step ? { cell: to, time } : null;
    to.tabIndex = 0;
    to.focus({ preventScroll: true });
    if (step) {
      const sc = g.querySelector(".lv-guide-scroll");
      const left = sc.scrollLeft;
      to.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
      sc.scrollLeft = left;
      return true;
    }
    to.scrollIntoView({
      block: "nearest",
      inline: to.matches(".lv-chan-link, .lv-star") ? "nearest" : "center",
      behavior: V || matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth",
    });
    return true;
  }

  // A channel's number typed on the guide (a remote's number keys, or a keyboard's) goes to it: in this view
  // if it's here, else in every channel by number.
  const J = { buf: "", t: 0 };
  function jumpShow(text) {
    const g = view.querySelector("[data-lv-guide]");
    if (!g) return;
    let b = g.querySelector(".lv-jump");
    if (!b) {
      b = document.createElement("p");
      b.className = "lv-jump";
      b.setAttribute("role", "status");
      g.append(b);
    }
    b.innerHTML = text;
    b.hidden = !text;
  }
  function jumpGo() {
    clearTimeout(J.t);
    const num = J.buf;
    J.buf = "";
    const vis = visibleChannels(),
      byNum = (a, b) => parseFloat(a.num) - parseFloat(b.num);
    const c = vis.find((x) => x.num === num) || vis.filter((x) => x.num.startsWith(num)).sort(byNum)[0];
    if (!c) {
      jumpShow(`No channel ${esc(num)}`);
      J.t = setTimeout(() => jumpShow(""), 1600);
      return;
    }
    jumpShow("");
    if (!sections().some(([, l]) => l.includes(c))) {
      S.group = "all";
      S.find = "";
      view.innerHTML = guidePage();
      mountGuide();
    }
    const g = view.querySelector("[data-lv-guide]"),
      sc = g.querySelector(".lv-guide-scroll");
    if (V) {
      const i = V.flat.findIndex((x) => x.c === c);
      sc.scrollTop = Math.max(0, V.off[i] - 2 * V.rh);
      fillWindow(true);
    }
    const link = g.querySelector(`.lv-chan-link[data-lv-watch="${CSS.escape(c.id)}"]`),
      to = link?.closest(".lv-row")?.querySelector(".lv-cell.is-now") || link;
    if (!to) return;
    g.querySelectorAll(`:is(${guideStops})[tabindex="0"]`).forEach((x) => {
      x.tabIndex = -1;
    });
    to.tabIndex = 0;
    to.focus({ preventScroll: true });
    to.scrollIntoView({ block: "center", inline: "nearest" });
    if (V) V.stop = null;
  }

  /* ---------- The channel grid ---------- */

  function channelsPage() {
    // For zapping, each channel once: in the first section that has it (Favorites before its group).
    const seen = new Set();
    const secs = sections()
      .map(([name, list]) => [name, list.filter((c) => !seen.has(c.id) && seen.add(c.id))])
      .filter(([, l]) => l.length);
    const card = (c) => {
      const p = onNow(c),
        n = p && nextOf(c, p),
        wk = workOf(p);
      const pct = p ? Math.round(((NOW - p.at) / p.len) * 100) : 0;
      const fav = S.favorites.has(c.id);
      return `<li class="lv-card${c.offline ? " is-offline" : ""}">
        <a class="lv-card-main" href="#live/watch/${c.id}">
          ${unseen(watchLabel(c), true)}
          <span class="lv-card-art">${wk ? `<img src="${esc(wk.art)}" alt="" loading="lazy" onerror="this.parentNode.querySelector('.lv-logo')?.classList.replace('is-badge','is-plate');this.remove()">` : ""}${logo(c, wk ? "is-badge" : "is-plate")}
            ${p && isRecorded(p) ? `<span class="lv-card-rec">${recMark()}</span>` : ""}${c.offline ? `<span class="lv-card-off" aria-hidden="true">${icon("offline")}Offline</span>` : castOf(c.id) !== null ? `<span class="lv-card-cast" aria-hidden="true">${icon("cast")}On ${esc(devName(castOf(c.id)))}</span>` : ""}</span>
          <span class="lv-card-text"><small class="lv-card-ch" aria-hidden="true">${esc(c.num)} <span dir="auto">${esc(c.name)}</span>${twinTag(c)}</small><strong dir="auto">${p ? esc(p.title) : c.guide === null ? "No guide" : "Nothing listed"}</strong>
            <small>${p ? namesLine(dotted(linedUp(progLine(p)), [`${p.at + p.len - NOW} min left`])) : "&nbsp;"}</small></span>
          ${p ? `<span class="lv-card-progress" aria-hidden="true"><span style="width:${pct}%"></span></span>` : ""}
          <span class="lv-card-next">${n ? `<b>${clock(n.at)}</b> <span dir="auto">${esc(n.title)}</span>` : "&nbsp;"}</span>
        </a>
        <button type="button" class="lv-star on-art" data-lv-star="${c.id}" aria-pressed="${fav}" aria-label="${fav ? "Remove" : "Add"} ${spoken(c)} ${fav ? "from" : "to"} Favorites">${fav ? filled("star") : icon("star")}</button></li>`;
    };
    return `${head("channels")}<div class="lv-bar"><p class="lv-bar-note">On now, ${clock(NOW)}</p><label class="lv-find">${icon("search")}<input type="search" placeholder="Find a channel" aria-label="Find a channel by name or number" value="${esc(S.find)}" data-lv-find></label></div>
      ${groupPills("channels")}
      ${isBig() && manyGroups() && S.group === "start" && !S.find && !S.favorites.size && !S.recent.length && !S.pinned.length ? startPanel(false) : ""}
      ${secs
        .map(([name, list]) => {
          if (!list.length) return "";
          // Where you start, a dozen from each group and a way to the rest; one group, or what's found, 60 at a time.
          const capped = S.group === "start",
            shown = list.slice(0, capped ? 12 : S.chShown),
            rest = list.length - shown.length,
            id = "lvg-" + name.replace(/\W/g, "");
          const v = name === "Favorites" ? "favorites" : name === "Recently watched" ? "recent" : name;
          return `<section class="lv-chgroup" aria-labelledby="${id}"><h2 id="${id}">${groupTag(name)}${list.length > 12 ? `<small>${list.length.toLocaleString("en-US")}</small>` : ""}</h2><ul class="lv-cards">${shown.map(card).join("")}</ul>
          ${
            rest > 0
              ? capped
                ? `<button type="button" class="lv-btn secondary lv-seeall" data-lv-group="${esc(v)}">See all ${list.length.toLocaleString("en-US")} in ${esc(groupLabel(name))}</button>`
                : `<div class="lv-more"><p>Showing ${shown.length.toLocaleString("en-US")} of ${list.length.toLocaleString("en-US")}</p><button type="button" class="lv-btn secondary" data-lv-more>Show ${Math.min(CH_PAGE, rest)} more</button></div>`
              : ""
          }</section>`;
        })
        .join("")}`;
  }

  /* ---------- A program's detail ---------- */

  const dlg = document.createElement("dialog");
  dlg.className = "lv-dialog adm";
  dlg.setAttribute("aria-labelledby", "lv-dlg-title");
  document.body.append(dlg);
  let dlgReturn = null;
  dlg.addEventListener("close", () => {
    dlg.classList.remove("lv-picker-dlg", "lv-menu-dlg");
    // A dialog opened from its address leaves it when it closes.
    if (/^#live\/(program|rule)\//.test(location.hash)) {
      const back = dlg.dataset.back || "#live";
      history.replaceState(null, "", back);
      shownHashFix();
    }
    dlgReturn?.focus?.();
  });
  const shownHashFix = () => {
    try {
      shownHash = location.hash;
    } catch {}
  };
  dlg.addEventListener("click", (e) => {
    if (e.target === dlg) dlg.close();
  });
  dlg.addEventListener(
    "toggle",
    (e) => {
      const d = e.target.closest?.("details[data-lv-region]");
      if (d?.open) fillRegion(d);
    },
    true,
  );

  function programDialog(p) {
    const c = chById(p.ch),
      wk = workOf(p),
      d = p.day;
    const now = d === 0 && p.at <= NOW && NOW < p.at + p.len,
      past = d === 0 && p.at + p.len <= NOW;
    const pct = now ? Math.round(((NOW - p.at) / p.len) * 100) : 0;
    const r = ruleOf(p),
      lim = limits();
    const recState = !isRecorded(p)
      ? ""
      : recNow(p)
        ? "Recording now"
        : r && seesRule(r)
          ? r.kind === "series"
            ? `Will record: your “${esc(r.title)}” rule`
            : "Will record"
          : S.recording[p.id]
            ? "Will record"
            : "";
    const others = wk?.kind === "episode" || wk?.kind === "film" ? airings(p).slice(0, 3) : [];
    const series = wk?.kind === "episode" || /S\d+ E\d+/.test(p.line || "");
    // Without a picture (no match, or none found), the channel's plate stands in.
    const plate = `<span class="lv-dlg-plate">${logo(c, "is-plate")}</span>`;
    const hero = wk
      ? `<img class="lv-dlg-art" src="${esc(wk.kind === "episode" ? wk.art : wk.backdrop)}" alt="" onerror="this.outerHTML=this.dataset.plate" data-plate="${esc(plate)}">`
      : plate;
    dlg.innerHTML = `<div class="lv-dlg-hero">${hero}<button type="button" class="lv-dlg-x" data-lv-close aria-label="Close">${icon("close")}</button>
        <div class="lv-dlg-over"><p class="lv-dlg-ch">${wk ? logo(c) : ""}<span>${namesLine(channelled(c), true)}</span></p></div></div>
      <div class="lv-dlg-body">
        <h2 id="lv-dlg-title" dir="auto">${esc(p.title)}</h2>
        <p class="lv-dlg-line"><span>${namesLine(dotted(linedUp(progLine(p)), [`${d === 0 ? (now ? "On now" : past ? "Earlier today" : "Tonight") : dayLabel(d)}, ${span(p.at, p.at + p.len)}`], [mins(p.len)]), true)}</span> ${tags(p)}</p>
        ${now ? `<div class="lv-dlg-progress"><progress max="100" value="${pct}" aria-label="How far it is"></progress><span>${p.at + p.len - NOW} min left</span></div>` : ""}
        ${recState && !past ? `<p class="lv-dlg-rec">${recMark(recState)}</p>` : ""}
        ${wk?.summary ? `<p class="lv-dlg-summary">${esc(wk.summary)}</p>` : `<p class="lv-dlg-summary muted">${past ? "This has aired." : "The guide has no summary for this program."}</p>`}
        ${c.offline ? `<div class="lv-notice trouble">${icon("offline")}<p><strong>${esc(c.name)} is offline.</strong> None of its feeds is playing right now; Bosh keeps trying them.</p></div>` : ""}
        <div class="lv-dlg-actions">
          ${now ? watchButton(c) : ""}
          ${!past && lim.record && !isRecorded(p) ? `<button type="button" class="lv-btn ${now ? "secondary" : "primary"}" data-lv-record="${p.id}">${icon("rec")}${wk?.kind === "film" ? "Record this movie" : "Record"}</button>${series ? `<button type="button" class="lv-btn secondary" data-lv-record-series="${p.id}">${icon("series")}Record series</button>` : ""}` : ""}
          ${!past && lim.record && (S.recording[p.id] || (r && seesRule(r))) ? `<a class="lv-btn secondary" href="#live/rule/${r && seesRule(r) ? r.id : "new-" + p.id}" data-lv-go>${icon("pencil")}${r && seesRule(r) && r.kind === "series" ? "Change the rule" : "Recording options"}</a>${S.recording[p.id] ? `<button type="button" class="lv-btn quiet" data-lv-unrecord="${p.id}">${recNow(p) ? "Stop" : "Don’t record"}</button>` : ""}` : ""}
          ${wk ? `<a class="lv-btn quiet lv-dlg-work" href="${wk.href}" data-lv-go>${icon(wk.kind === "film" ? "film" : "tv")}${wk.kind === "episode" ? `${esc(wk.title)} in your library` : "In your library"}${icon("right")}</a>` : ""}
        </div>
        ${others.length ? `<div class="lv-dlg-also"><h3>Also airs</h3><ul>${others.map((o) => `<li><button type="button" class="lv-also" data-lv-program="${o.id}">${logo(chById(o.ch))}<span><strong>${dayLabel(o.day)}, ${clock(o.at)}</strong><small>${esc(chLabel(chById(o.ch)))}${o.line === "Repeat" ? " · Repeat" : ""}</small></span></button></li>`).join("")}</ul></div>` : ""}
        ${wk?.kind === "episode" && wk.missing ? `<p class="lv-dlg-note">${icon("alert")}This episode isn’t in your library yet. A recording would be its copy.</p>` : wk && !wk.missing ? `<p class="lv-dlg-note">${icon("check")}Already in your library${wk.kind === "episode" ? ", so a series rule skips it" : ""}.</p>` : !wk ? `<p class="lv-dlg-note">Not matched to a work in your library. A recording of it becomes a work of its own, with the guide’s details.</p>` : ""}
      </div>`;
    dlg.dataset.back = d ? `#live/day-${d}` : "#live";
  }
  // Other airings of the same work or title in the guide's days.
  function airings(p) {
    const same = (x) =>
      x.id !== p.id && (p.work ? JSON.stringify(x.work) === JSON.stringify(p.work) : x.title === p.title);
    const out = [];
    for (let d = 0; d < 7; d++)
      for (const c of visibleChannels())
        for (const x of programs(c, d)) if (same(x) && !(d === 0 && x.at < NOW)) out.push(x);
    return out.sort((a, b) => a.day - b.day || a.at - b.at);
  }
  function openDialog(html, back) {
    dlgReturn = document.activeElement?.closest?.("main, .player") ? document.activeElement : dlgReturn;
    if (!dlg.open) dlg.showModal();
    (dlg.querySelector("h2") || dlg).setAttribute("tabindex", "-1");
    // The first action, else the rule's chosen kind, else the heading (querySelector would take whichever comes first in the page).
    (
      dlg.querySelector(".lv-dlg-actions .lv-btn") ||
      dlg.querySelector("[autofocus]") ||
      dlg.querySelector("[name=lv-kind]:checked") ||
      dlg.querySelector("h2")
    )?.focus();
  }

  /* ---------- A recording rule ---------- */

  const PADS = [0, 1, 2, 5, 10, 15, 30, 60];
  // On a phone, Stop recording is under Cancel and Save: moved in the page, so Tab follows what's seen.
  const stopUnder = matchMedia("(max-width: 680px)");
  function ruleDialog(r, p, libraryRemoved = false) {
    const isNew = !r.id;
    const c = p && chById(p.ch);
    const kinds =
      r.kind === "movie" || (p && workOf(p)?.kind === "film")
        ? [
            ["program", "This airing"],
            ["movie", "This movie, at any airing"],
          ]
        : r.kind === "program" && !p?.work && !/S\d+ E\d+/.test(p?.line || "")
          ? [["program", "This program"]]
          : [
              ["program", "This episode"],
              ["series", "The series"],
            ];
    const owner = r.by && r.by !== mock.profile.id ? nameOf(r.by) : "";
    const padSel = (id, label, v) =>
      `<div class="field"><label for="${id}">${label}</label><div class="control"><select id="${id}">${PADS.map((n) => `<option value="${n}"${n === v ? " selected" : ""}>${n === 0 ? "On time" : n + " min"}</option>`).join("")}</select>${icon("down", "chev")}</div></div>`;
    dlg.innerHTML = `<form class="lv-rule" method="dialog" novalidate>
      <div class="lv-rule-head"><h2 id="lv-dlg-title">${isNew ? "Record" : "Recording rule"}</h2><button type="button" class="lv-dlg-x on-paper" data-lv-close aria-label="Close">${icon("close")}</button></div>
      <p class="lv-rule-what">${c ? logo(c) : ""}<span><strong dir="auto">${esc(r.title)}</strong><small>${p ? namesLine(dotted(linedUp(progLine(p)), [`${whenOn(p.day, p.at)} on `, ...channelled(c)]), true) : r.channel === "any" ? "On any channel" : `On ${esc(chLabel(chById(r.channel)))}`}${unseen(p && c.offline && "Offline")}</small></span></p>
      ${owner ? `<p class="lv-rule-owner">${icon("lock")}${esc(possessive(owner, "’"))} rule. ${mock.admin ? "As an administrator, you can change it; they’re told." : ""}</p>` : ""}
      ${kinds.length > 1 ? `<fieldset class="seg lv-seg"><legend>Record</legend><div class="seg-track">${kinds.map(([v, t]) => `<label><input type="radio" name="lv-kind" value="${v}"${r.kind === v ? " checked" : ""}><span>${t}</span></label>`).join("")}</div></fieldset>` : ""}
      <div class="lv-rule-series"${r.kind === "series" ? "" : " hidden"}>
        <fieldset class="choice"><legend>Episodes</legend>
          <label><input type="radio" name="lv-eps" value="all"${r.episodes !== "new" ? " checked" : ""}><span>Every episode<small>Except ones already in your library</small></span></label>
          <label><input type="radio" name="lv-eps" value="new"${r.episodes === "new" ? " checked" : ""}><span>New episodes only<small>As the guide marks them: first aired this week</small></span></label>
        </fieldset>
        <fieldset class="choice"><legend>Channel</legend>
          <label><input type="radio" name="lv-ch" value="any"${r.channel === "any" ? " checked" : ""}><span>Any channel it airs on</span></label>
          <label><input type="radio" name="lv-ch" value="one"${r.channel !== "any" ? " checked" : ""}><span>Only ${esc(chLabel(chById(r.channel === "any" ? p?.ch || "drama" : r.channel)))}</span></label>
        </fieldset>
      </div>
      <div class="row lv-pads">${padSel("lv-before", "Start early", r.before)}${padSel("lv-after", "End late", r.after)}</div>
      <fieldset class="choice lv-keep"><legend>Keep</legend>
        <label><input type="radio" name="lv-keep" value="all"${r.keep === "all" ? " checked" : ""}><span>All of them</span></label>
        <label class="lv-keep-n"><input type="radio" name="lv-keep" value="latest"${r.keep === "latest" ? " checked" : ""}><span>The latest <select aria-label="How many to keep" id="lv-keepn">${[1, 2, 3, 5, 10, 20].map((n) => `<option${n === (r.keepN || 5) ? " selected" : ""}>${n}</option>`).join("")}</select></span></label>
        <label><input type="radio" name="lv-keep" value="watched"${r.keep === "watched" ? " checked" : ""}><span>Each until ${owner ? esc(owner) + " has" : "you’ve"} watched it<small>Then it’s removed the next morning</small></span></label>
      </fieldset>
      <fieldset class="seg lv-seg"><legend>Priority</legend><div class="seg-track">${["low", "normal", "high"].map((v) => `<label><input type="radio" name="lv-pri" value="${v}"${r.priority === v ? " checked" : ""}><span>${PRI[v]}</span></label>`).join("")}</div><p class="hint">When recordings need more connections than there are, the highest priority records first.</p></fieldset>
      ${libraryRemoved ? `<p class="lv-notice trouble" id="lv-lib-gone">${icon("alert")}<span>The library this rule used was removed. It records nothing until you choose another.</span></p>` : ""}
      <div class="field"><label for="lv-lib">Goes into</label><div class="control"><select id="lv-lib"${libraryRemoved ? ' required aria-describedby="lv-lib-gone"' : ""}>${libraryRemoved ? '<option value="" selected>Choose a library</option>' : ""}${["TV Shows", "Movies"].map((l) => `<option${l === r.library && !libraryRemoved ? " selected" : ""}>${l}</option>`).join("")}</select>${icon("down", "chev")}</div><p class="hint">Recordings land on their episode or movie, beside its other copies.</p></div>
      <div class="lv-rule-foot">${isNew ? "" : `<button type="button" class="lv-btn danger" data-lv-drop-rule="${r.id}">Stop recording ${r.kind === "series" ? "this series" : "this"}…</button>`}<span class="lv-grow"></span>
        <button type="button" class="lv-btn quiet" data-lv-close>Cancel</button><button class="lv-btn primary" data-lv-save-rule="${r.id || ""}" data-program="${p?.id || ""}">${isNew ? (r.kind === "series" ? "Record the series" : "Record") : "Save"}</button></div>
    </form>`;
    dlg.dataset.back = "#live/recordings/rules";
    const foot = dlg.querySelector(".lv-rule-foot"),
      stop = foot.querySelector("[data-lv-drop-rule]");
    stopUnder.onchange = () => stop && (stopUnder.matches ? foot.append(stop) : foot.prepend(stop));
    stopUnder.onchange();
    // One being edited is saved once something changes; a new one can be at once.
    const form = dlg.querySelector("form"),
      save = dlg.querySelector("[data-lv-save-rule]"),
      chosen = () =>
        JSON.stringify([...form.elements].map((c) => (/checkbox|radio/.test(c.type) ? c.checked : c.value)));
    const opened = chosen();
    form.oninput = () => {
      save.setAttribute("aria-disabled", String(!isNew && chosen() === opened));
      const library = dlg.querySelector("#lv-lib");
      if (library.value) window.boshAdmin.clearFieldError(library);
    };
    form.oninput();
    dlg.querySelectorAll("[name=lv-kind]").forEach(
      (x) =>
        (x.onchange = () => {
          dlg.querySelector(".lv-rule-series").hidden = x.value !== "series" || !x.checked;
        }),
    );
  }

  /* ---------- Recordings: the schedule and the rules ---------- */

  function recordingsPage(sub, gone) {
    const all = scheduled();
    const vis = all.filter((x) => seesRule(x.r));
    const k = conflict();
    const tabs = `<nav class="section-links lv-subtabs" aria-label="Recordings"><a href="#live/recordings"${sub ? "" : ' aria-current="page"'}>Coming up<small>${vis.length}</small></a><a href="#live/recordings/recorded"${sub === "recorded" ? ' aria-current="page"' : ""}>Recorded<small>${RECORDED.filter((x) => seesRule({ by: x.by })).length}</small></a><a href="#live/recordings/rules"${sub === "rules" ? ' aria-current="page"' : ""}>Rules<small>${RULES.filter(seesRule).length}</small></a></nav>`;
    if (sub === "rules")
      return `${head("recordings")}${tabs}${S.flash ? `<p class="lv-notice good" role="status">${icon("check")}<span>${S.flash}</span></p>` : ""}${rulesList(gone)}`;
    if (sub === "recorded")
      return `${head("recordings")}${tabs}${S.flash ? `<p class="lv-notice good" role="status">${icon("check")}<span>${S.flash}</span></p>` : ""}${recordedList()}`;
    const days = [...new Set(vis.map((x) => x.d))];
    const row = (x) => {
      const { p, r, c } = x,
        wk = workOf(p);
      const missed = k && k.missed.p.id === p.id && k.missed.r === r;
      const state = x.now
        ? `${recMark("Recording now")}<small>${p.at + p.len + r.after - NOW} min to go</small>`
        : missed
          ? `<span class="lv-will-miss">${icon("alert")}Will be missed</span>`
          : x.moved
            ? `<span class="lv-moved">${icon("check")}Moved here</span>`
            : `<span class="lv-sched">${icon("clock")}Scheduled</span>`;
      return `<li class="lv-srow${x.now ? " is-now" : ""}${missed ? " is-missed" : ""}">
        <span class="lv-stime"><strong>${clock(p.at - r.before)}</strong><small>to ${clock(p.at + p.len + r.after)}</small></span>
        <span class="lv-sart">${wk ? `<img src="${esc(wk.art)}" alt="" loading="lazy" onerror="this.remove()">` : logo(c, "is-plate")}</span>
        <span class="lv-swhat"><strong dir="auto">${esc(p.title)}</strong><small>${namesLine(dotted(linedUp(progLine(p)), channelled(c), [mock.admin && !mine(r) ? `${possessive(nameOf(r.by), "’")} rule` : r.kind === "series" ? "Series rule" : ""].filter(Boolean)), true)}</small></span>
        <span class="lv-sstate">${state}</span>
        <button type="button" class="lv-icon-btn" data-lv-program="${p.id}" aria-label="Details: ${esc(p.title)}, ${whenOn(x.d, p.at)}">${icon("right")}</button></li>`;
    };
    return `${head("recordings")}${tabs}
      ${S.flash ? `<p class="lv-notice good" role="status">${icon("check")}<span>${S.flash}</span></p>` : ""}
      ${k && k.list.some((x) => seesRule(x.r)) ? conflictCard(k) : ""}
      ${
        vis.length
          ? days
              .map(
                (d) =>
                  `<section class="lv-sday" aria-labelledby="sd-${d}"><h2 id="sd-${d}">${dayLong(d)}</h2><ul class="lv-slist">${vis
                    .filter((x) => x.d === d)
                    .map(row)
                    .join("")}</ul></section>`,
              )
              .join("")
          : `<div class="empty-state">${icon("rec")}<h2>Nothing to record yet</h2><p>Open a program in the guide and choose Record, or Record series to get every episode.</p><a href="#live">Go to the guide</a></div>`
      }
      <p class="lv-guide-foot">Recordings go into your libraries, on their episode or movie. ${mock.admin ? "Members see their own here." : "Other people’s recordings aren’t listed."}</p>`;
  }
  function conflictCard(k) {
    const missed = k.missed;
    const later = airings(missed.p).find((o) => o.day >= k.day && o.id !== missed.p.id);
    const canFix = seesRule(missed.r);
    const who = (x) =>
      seesRule(x.r) ? (mock.admin && !mine(x.r) ? esc(possessive(nameOf(x.r.by), "’")) : "Your") : "Another profile’s";
    const title = seesRule(missed.r) ? esc(missed.p.title) : "Another recording";
    return `<details class="lv-clash">
      <summary>${icon("alert")}<span><strong>${title} will be missed</strong><small>${dayLabel(k.day)} at ${clock(k.at)} · 3 recordings, 2 connections</small></span></summary>
      <p class="lv-clash-label">${esc(k.provider.name)} can record two channels at once. ${title} has the lowest priority.</p>
      <ol class="lv-clash-list">${k.list
        .map(
          (
            x,
          ) => `<li class="${x === missed ? "is-out" : ""}"><span class="lv-clash-bar" style="--a:${(x.p.at - 1200) / 180};--b:${(x.p.at + x.p.len - 1200) / 180}"><i></i></span>
        <span><strong dir="auto">${seesRule(x.r) ? esc(x.p.title) : "Another recording"}</strong><small>${namesLine(dotted([span(x.p.at - x.r.before, x.p.at + x.p.len + x.r.after)], seesRule(x.r) && channelled(x.c), [{ html: `${who(x)} rule, ${PRI[x.r.priority].toLowerCase()} priority` }]), true)}</small></span>
        ${x === missed ? '<span class="lv-will-miss">Will be missed</span>' : '<span class="lv-sched">Records</span>'}</li>`,
        )
        .join("")}</ol>
      ${
        canFix
          ? `<div class="lv-clash-fixes"><p class="lv-clash-label">Ways to fix it</p>
        ${later && !S.fixed ? `<button type="button" class="lv-fix" data-lv-fix="airing"><strong>Record another airing</strong><small>${dayLabel(later.day)} at ${clock(later.at)} on ${esc(chLabel(chById(later.ch)))}. Nothing else needs Northwind IPTV then.</small></button>` : ""}
        ${S.fixed ? "" : `<button type="button" class="lv-fix" data-lv-fix="priority"><strong>Raise ${esc(possessive(missed.p.title, "’"))} priority</strong><small>Then ${seesRule(k.list[1].r) ? esc(k.list[1].p.title) : "another recording"} is missed instead.</small></button>`}
        <a class="lv-fix" href="#settings/live-tv"><strong>${mock.admin ? "Add a connection" : "Ask for another connection"}</strong><small>${mock.admin ? "A second provider for these channels, or a bigger plan with Northwind." : "An administrator can add a provider."}</small></a>
      </div>`
          : `<p class="lv-clash-label">${mock.admin ? "" : "It isn’t yours to change: ask whoever made the rule."}</p>`
      }
    </details>`;
  }
  // What ended: a row each with its time, the channel's plate, what it is (a link to its work once recorded), how it went, and Delete.
  function recordedList() {
    const list = RECORDED.filter((x) => seesRule({ by: x.by }));
    if (!list.length)
      return `<div class="empty-state">${icon("rec")}<h2>Nothing recorded yet</h2><p>What your rules record shows here once it ends, and plays from its work’s page like any copy. Recordings are kept here for 30 days.</p></div>`;
    const dayOf = (d) =>
      d === -1
        ? "Yesterday"
        : new Date(Date.now() + d * 864e5).toLocaleDateString("en-US", {
            weekday: "long",
            month: "long",
            day: "numeric",
          });
    const days = [...new Set(list.map((x) => x.d))];
    const row = (x) => {
      const c = chById(x.ch);
      const state =
        x.state === "recorded"
          ? `<span class="lv-done">${icon("check")}${x.gaps ? "Recorded, with gaps" : "Recorded"}</span><small>${x.size}</small>`
          : `<span class="lv-failed">${icon("alert")}${x.state === "missed" ? "Missed" : "Failed"}</span><small>${esc(x.why)}</small>`;
      const title = `<strong dir="auto">${esc(x.title)}</strong>`;
      return `<li class="lv-srow${x.state === "recorded" ? "" : " is-missed"}">
        <span class="lv-stime"><strong>${clock(x.at)}</strong><small>to ${clock(x.at + x.len)}</small></span>
        <span class="lv-sart">${logo(c, "is-plate")}</span>
        <div class="lv-srest"><span class="lv-swhat">${x.state === "recorded" && x.href ? `<a href="${x.href}">${title}</a>` : title}<small>${namesLine(dotted(linedUp(x.line), channelled(c), mock.admin && x.by !== mock.profile.id && [possessive(nameOf(x.by), "’")]), true)}</small></span>
        <span class="lv-sstate">${state}</span>
        <span class="lv-srow-acts">${x.state === "recorded" && x.key ? (window.downloadControl?.(x.key, x.title) || "").replace("sheet-secondary", "lv-btn secondary") : ""}<button type="button" class="lv-btn quiet" data-lv-delete-rec="${x.id}">Delete<span class="sr-only">: ${esc(x.title)}</span></button></span></div></li>`;
    };
    return `${days
      .map(
        (d) =>
          `<section class="lv-sday" aria-labelledby="rd-${-d}"><h2 id="rd-${-d}">${dayOf(d)}</h2><ul class="lv-slist is-recorded">${list
            .filter((x) => x.d === d)
            .map(row)
            .join("")}</ul></section>`,
      )
      .join("")}
      <p class="lv-guide-foot">Recordings go into your libraries, on their episode or movie. ${mock.admin ? "Members see their own here." : "Other people’s recordings aren’t listed."}</p>`;
  }
  // `gone`: the rule whose library was removed, so it records nothing.
  function rulesList(gone) {
    const list = RULES.filter(seesRule);
    const keepText = (r) =>
      r.keep === "all" ? "Keeps all" : r.keep === "latest" ? `Keeps the latest ${r.keepN}` : "Keeps each until watched";
    const next = (r) => scheduled().find((x) => x.r === r);
    return list.length
      ? `<ul class="lv-rules">${list
          .map((r) => {
            const n = next(r);
            const removed = r === gone;
            const wk = r.work && (r.work.startsWith("show") ? showOf(r.work) : null);
            const f = r.work && filmOf(r.work);
            return `<li class="lv-rrow"><a class="lv-rmain" href="#live/rule/${r.id}${removed ? "/state-library-removed" : ""}">
        <span class="lv-sart">${wk ? `<img src="${esc(wk.poster)}" alt="" class="is-poster" onerror="this.remove()">` : f ? `<img src="${f[0]}.jpg" alt="" class="is-poster" onerror="this.remove()">` : logo(chById(r.channel === "any" ? "drama" : r.channel), "is-plate")}</span>
        <span class="lv-swhat"><strong dir="auto">${esc(r.title)}</strong><small>${r.kind === "series" ? (r.episodes === "new" ? "New episodes" : "Every episode") : r.kind === "movie" ? "The movie, at any airing" : "One program"} · ${r.channel === "any" ? "Any channel" : esc(chLabel(chById(r.channel)))}</small>
          <small>${[r.before || r.after ? `${r.before} min early, ${r.after} late` : "On time", keepText(r), mock.admin && !mine(r) ? esc(possessive(nameOf(r.by), "’")) : ""].filter(Boolean).join(" · ")}</small></span>
        <span class="lv-rpri pri-${r.priority}">${r.priority === "normal" ? "" : icon("priority")}${PRI[r.priority]}</span>
        <span class="lv-rnext">${removed ? `<small>Records nothing</small><span class="lv-failed">${icon("alert")}Library removed</span>` : n ? (n.d === 0 && n.p.at <= NOW && NOW < n.p.at + n.p.len ? `<small>Now</small>${recMark("Recording")}` : `<small>Next</small>${dayLabel(n.d)}, ${clock(n.p.at)}`) : "<small>Next</small>Not in the guide yet"}</span>${icon("right", "lv-go")}</a></li>`;
          })
          .join("")}</ul>
      <p class="lv-guide-foot">To add a rule, open a program in the guide and choose Record or Record series.</p>`
      : `<div class="empty-state">${icon("series")}<h2>No rules yet</h2><p>Record series on a program makes one, and records every episode the guide shows.</p><a href="#live">Go to the guide</a></div>`;
  }

  /* ---------- Empty and limited ---------- */

  function notSetUp() {
    return `${head("guide")}<div class="empty-state lv-empty">${icon("live")}
      ${
        mock.admin
          ? `<h2>Set up Live TV</h2><p>Add an IPTV subscription (M3U or Xtream) or an HDHomeRun tuner, and its channels and guide show here for everyone you let watch.</p><a href="#settings/live-tv/providers/new">Add a provider</a><a class="empty-link" href="#settings/live-tv/guides">Guides</a>`
          : `<h2>Live TV isn’t set up yet</h2><p>When ${esc(Object.values(sampleProfiles).find((p) => p.role === "Owner")?.name || "the owner")} adds a provider, the channels and their guide show here.</p>`
      }</div>`;
  }
  function notAllowed() {
    return `<div class="empty-state lv-empty">${icon("lock")}<h2>Live TV isn’t on for ${esc(mock.profile.name)}</h2><p>Whoever manages your profile can turn it on.</p><a href="#home">Go to Home</a></div>`;
  }

  /* ---------- The live player ---------- */

  const LP = {
    ch: null,
    behind: 0,
    paused: false,
    buffer: 300,
    state: "",
    panel: "",
    timer: 0,
    rec: null,
    muted: false,
    failedOver: false,
    mini: false,
    cast: null,
    changing: false,
    changeT: 0,
    notice: "",
  };
  const lp = document.createElement("section");
  lp.className = "player lv-player";
  lp.hidden = true;
  lp.setAttribute("aria-label", "Live TV player");
  document.body.append(lp);
  // Said once the player has gone (stopping the small player).
  const pageSay = document.createElement("p");
  pageSay.className = "adm-sr";
  pageSay.setAttribute("aria-live", "polite");
  document.body.append(pageSay);
  const announce = (t) => {
    pageSay.textContent = "";
    setTimeout(() => {
      pageSay.textContent = t;
    }, 100);
  };
  const fmtS = (s) => {
    s = Math.round(s);
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  };
  const spokenS = (s) => {
    s = Math.round(s);
    const m = Math.floor(s / 60),
      x = s % 60;
    return (
      [m && `${m} minute${m > 1 ? "s" : ""}`, x && `${x} second${x > 1 ? "s" : ""}`].filter(Boolean).join(" ") ||
      "0 seconds"
    );
  };
  function frameFor(c, p) {
    const wk = workOf(p);
    if (wk) return `<img alt="" src="${esc(wk.kind === "episode" ? wk.art : wk.backdrop)}" onerror="this.remove()">`;
    return `<span class="p-noframe lv-plate" aria-hidden="true">${logo(c, "is-plate")}<span>${esc(p?.title || c.name)}</span></span>`;
  }
  function openPlayer(parts) {
    const c = chById(parts[2]);
    if (!c) return;
    const sample = (parts.find((x) => x?.startsWith("state-")) || "").slice(6);
    // Where it plays: a device the address names (Watch on, just this time), else the
    // device already playing this channel for this profile (its remote opens), else
    // where Play goes. "here" is this browser, just this time.
    const onArg = parts.find((x) => /^on-\d+$/.test(x || ""));
    const destination = onArg ? Number(onArg.slice(3)) : selectedDevice;
    const together = !parts.includes("here") && !sample && window.playGroups.name(destination);
    LP.group = together ? destination : null;
    if (together) {
      const session = window.playGroups.start(destination);
      casts.set(destination, { ...session, title: [c.id, c.name], channel: c.id, paused: false, behind: 0 });
      updateDevices();
      if (!session.members.includes(thisBrowser)) {
        location.hash = lastLive;
        if (!devicePicker.matches(":popover-open")) devicePicker.showPopover();
        return;
      }
    }
    let to = parts.includes("here") || together ? null : onArg ? destination : (castOf(c.id) ?? playsTo());
    if (!canCastLive(to)) to = null;
    // Opening the channel already playing here (the small player's Open) keeps it here.
    if (!onArg && LP.ch === c.id && !lp.hidden && LP.cast === null && (LP.mini || !LP.state)) to = null;
    if ((sample && !sample.startsWith("cast-")) || sample.startsWith("cast-panel")) to = null;
    if (to !== null) return openRemote(c, to, sample);
    // One thing plays at a time: a film's or an episode's small player stops for a channel.
    document.querySelector('section.player.mini:not(.lv-player) [data-p="close"]')?.click();
    const sameCh = LP.ch === c.id && !lp.hidden && LP.cast === null;
    LP.cast = null;
    LP.changing = false;
    clearTimeout(LP.changeT);
    // Opening the small player again keeps its place behind live and the buffer, and the card that waits in it.
    const waits = LP.mini && LP.ch === c.id ? LP.state : "";
    LP.mini = false;
    document.body.classList.remove("has-mini");
    LP.ch = c.id;
    LP.state = waits;
    LP.panel = "";
    if (!sameCh) {
      LP.behind = 0;
      LP.paused = false;
      LP.failedOver = false;
      LP.buffer = c.id === "seven" ? 300 : 70;
    }
    if (!S.recent.includes(c.id)) S.recent = [c.id, ...S.recent].slice(0, 6);
    if (c.offline) LP.state = "offline";
    if (sample === "behind") {
      LP.behind = 84;
      LP.paused = false;
    }
    if (sample === "paused") {
      LP.behind = 30;
      LP.paused = true;
    }
    if (["guide", "record"].includes(sample)) LP.panel = sample;
    if (sample.startsWith("cast-panel")) LP.panel = "cast";
    if (sample === "cast-panel-behind") {
      LP.behind = 84;
      LP.paused = false;
    }
    if (["no-connection", "taken-over", "offline", "switching", "taken-back"].includes(sample)) LP.state = sample;
    if (["no-connection-small", "no-connection-starting", "no-connection-unseen"].includes(sample))
      LP.state = "no-connection";
    LP.unseenHolds = sample === "no-connection-unseen";
    LP.smallHolds = sample === "no-connection-small";
    LP.startHolds = sample === "no-connection-starting";
    if (sample === "failover") LP.failedOver = true;
    LP.notSent = sample === "not-sent";
    if (sample === "recording") S.recording[onNow(c)?.id] = "program";
    // Cinema Classics is only on Northwind IPTV, whose two connections are in use.
    if (c.id === "classics" && !sample) LP.state = "no-connection";
    document.body.classList.add("player-full");
    lp.hidden = false;
    drawPlayer();
    clearInterval(LP.timer);
    LP.timer = setInterval(tick, 1000);
    if (sample === "failover" || sample === "not-sent")
      setTimeout(() => {
        LP.failedOver = false;
        LP.notSent = false;
        drawNotice();
      }, 9000);
    // A card's first focus is its way on (Choose another channel, Next channel), never Take over: one press on a remote mustn't stop someone's picture.
    // After the router's own focus on main, which runs once this render returns.
    setTimeout(() =>
      (LP.state
        ? lp.querySelector(".p-card-actions .p-action") || lp.querySelector(".p-card-actions a")
        : LP.panel === "cast"
          ? lp.querySelector('#lv-cast [aria-pressed="true"]')
          : lp.querySelector('[data-lv-p="toggle"]')
      )?.focus(),
    );
  }
  // Stopping: the picture ends and the connection is free at once (live.md: a viewer leaving on purpose).
  function closePlayer(to = "#live") {
    if (lp.hidden) return;
    // Only the classes this player set: a film's player may be opening as this one stops.
    document.body.classList.remove(LP.mini ? "has-mini" : "player-full");
    clearInterval(LP.timer);
    lp.hidden = true;
    lp.innerHTML = "";
    lp.className = "player lv-player";
    LP.mini = false;
    // A cast plays on without its remote: it's in the cast menu.
    LP.cast = null;
    LP.changing = false;
    clearTimeout(LP.changeT);
    if (to && location.hash.startsWith("#live/watch/")) location.hash = to;
  }
  // Leaving while it plays shrinks it to the small player, as a film's does: the buffer and the place behind live stay.
  // A card (no connection, offline, taken over) has nothing playing to keep, so leaving it stops.
  function minimizePlayer() {
    if (lp.hidden || LP.mini) return;
    if (LP.state) return closePlayer(null);
    if (LP.cast !== null && document.querySelector("section.player.mini:not(.lv-player):not([hidden])"))
      return closePlayer(null);
    LP.mini = true;
    LP.panel = "";
    document.body.classList.remove("player-full");
    document.body.classList.add("has-mini");
    drawPlayer();
  }
  function tick() {
    if (lp.hidden) return clearInterval(LP.timer);
    if (LP.state) return;
    LP.buffer = Math.min(300, LP.buffer + 1);
    if (LP.paused) LP.behind = Math.min(LP.buffer, LP.behind + 1);
    drawSeek();
  }
  function drawPlayer() {
    if (LP.cast !== null) return drawRemote();
    // A card (no connection, offline) plays nothing, so this browser stays in its group. Changing feed plays on.
    const group = casts.get(LP.group);
    if (!group && (!LP.state || LP.state === "switching")) window.playGroups.leaveHere();
    const c = chById(LP.ch),
      p = onNow(c),
      n = p && nextOf(c, p),
      wk = workOf(p);
    const up = neighbor(c, 1),
      down = neighbor(c, -1);
    const stop = group ? `Stop ${esc(c.name)} on ${esc(castName(LP.group))}` : `Stop watching ${esc(c.name)}`;
    const rec = p && isRecorded(p);
    lp.className =
      "player lv-player" + (LP.mini ? " mini" : "") + (LP.paused ? " is-paused" : "") + (LP.state ? " is-blocked" : "");
    if (LP.mini) lp.removeAttribute("role");
    else lp.setAttribute("role", "main");
    const pct = p ? Math.round(((NOW - p.at) / p.len) * 100) : 0;
    lp.innerHTML = `
      <div class="p-frame">${frameFor(c, p)}</div>
      <div class="p-scrim" aria-hidden="true"></div>
      <div class="p-top">
        <button class="p-button" data-lv-p="leave" aria-label="${LP.state ? "Back to the guide" : "Leave the player (it keeps playing)"}" title="${LP.state ? "Back to the guide" : "Leave the player"}">${icon(LP.state ? "left" : "minimize")}</button>
        <div class="p-titles lv-ptitles">${logo(c)}<div><h1><span class="lv-program-title" dir="auto">${esc(p?.title || c.name)}</span>${rec ? ` <span class="lv-prec">${recMark(recNow(p) ? "Recording" : "Will record")}</span>` : ""}</h1><p>${namesLine(dotted(group && [castName(LP.group)], group && [window.playGroups.statusOf(group)], channelled(c), p && linedUp(progLine(p)), p && [span(p.at, p.at + p.len)]))}</p></div></div>
        ${LP.state ? "" : castButton()}
        <button class="p-button" data-lv-p="help" aria-label="Keyboard shortcuts" title="Keyboard shortcuts (?)">${icon("keyboard")}</button>
        ${LP.state ? "" : `<button class="p-button" data-lv-p="stop" aria-label="${stop}" title="${group ? stop : "Stop watching: frees the connection"}">${icon("close")}</button>`}
      </div>
      <div class="p-center"><button class="p-button p-big" data-lv-p="toggle" aria-label="${LP.paused ? "Play" : "Pause"}">${filled(LP.paused ? "play" : "pause")}</button></div>
      <div class="p-cornered lv-cornered"><p class="p-notice lv-notsent" hidden>${esc(notSentLine())}</p><div class="p-notice lv-failover" role="status" hidden></div></div>
      <div class="p-bottom">
        <div class="lv-seek">
          <span class="p-time lv-buf-label" aria-hidden="true"></span>
          <div class="p-bar lv-bar-live" role="slider" tabindex="0" aria-label="Pause buffer" aria-valuemin="0" aria-valuemax="${LP.buffer}"><div class="p-track"><span class="lv-empty-buf"></span><span class="p-buffered"></span><span class="p-played"></span></div><span class="p-thumb"></span></div>
          <span class="lv-liveness"></span>
        </div>
        ${p ? `<div class="lv-prog" aria-hidden="true"><span>${clock(p.at)}</span><span class="lv-prog-bar"><i style="width:${Math.round(((NOW - p.at) / p.len) * 100)}%"></i></span><span>${clock(p.at + p.len)}</span>${n ? `<span class="lv-next">${namesLine(["Next: ", named(n.title)])}</span>` : ""}</div>` : ""}
        <div class="p-controls">
          <div class="p-group">
            <button class="p-button p-play" data-lv-p="toggle" aria-label="${LP.paused ? "Play" : "Pause"}" title="${LP.paused ? "Play" : "Pause"} (K)">${filled(LP.paused ? "play" : "pause")}</button>
            <button class="p-button p-step" data-lv-p="back10" aria-label="Back 10 seconds" title="Back 10 seconds (J)">${icon("back10")}</button>
            <button class="p-button p-step" data-lv-p="fwd10" aria-label="Forward 10 seconds" title="Forward 10 seconds (L)">${icon("fwd10")}</button>
            <span class="lv-sep" aria-hidden="true"></span>
            <button class="p-button" data-lv-p="ch-up" aria-label="Channel up: ${esc(chLabel(up))}" title="Channel up: ${esc(chLabel(up))} (Page Up)">${icon("chUp")}</button>
            <button class="p-button" data-lv-p="ch-down" aria-label="Channel down: ${esc(chLabel(down))}" title="Channel down: ${esc(chLabel(down))} (Page Down)">${icon("chDown")}</button>
            <div class="p-volume"><button class="p-button" data-lv-p="mute" aria-label="Mute" title="Mute (M)">${icon("volume")}</button></div>
          </div>
          <div class="p-group">
            ${limits().record ? `<button class="p-button lv-recbtn${rec ? " is-on" : ""}" data-lv-p="record" aria-label="${rec ? "Recording: options" : "Record"}" title="Record (R)" aria-expanded="${LP.panel === "record"}" aria-controls="lv-record">${icon("rec")}</button>` : ""}
            <button class="p-button" data-lv-p="guide" aria-label="Guide" title="Guide (G)" aria-expanded="${LP.panel === "guide"}" aria-controls="lv-pguide">${icon("guide")}</button>
            <button class="p-button" data-lv-p="tracks" aria-label="Audio and subtitles" title="Audio and subtitles">${icon("subtitles")}</button>
            <button class="p-button" data-lv-p="full" aria-label="Full screen" title="Full screen (F)">${icon("full")}</button>
          </div>
        </div>
      </div>
      ${recordPanel(c, p)}
      ${playerGuide(c)}
      ${castPanel(c)}
      <div class="p-overlay"${LP.state && LP.panel !== "guide" ? "" : " hidden"}>${LP.state && LP.panel !== "guide" ? blockCard(c, p) : ""}</div>
      ${helpDialog()}
      <div class="p-mini-bar lv-mini-bar">
        <button class="p-mini-open" data-lv-p="expand"><span class="p-sr">Open the player: </span><strong dir="auto">${group ? namesLine(dotted([castName(LP.group)], p && [p.title])) : esc(p?.title || c.name)}</strong><small><span class="lv-mini-ch">${namesLine(channelled(c))}</span><span>·</span><span class="lv-mini-state"></span></small><small class="p-mini-said lv-notsent" hidden>${esc(notSentLine())}</small></button>
        <button class="p-button lv-mini-tolive" data-lv-p="live" aria-label="Back to live" title="Back to live" hidden>${icon("toLive")}<span>Live</span></button>
        <button class="p-button" data-lv-p="toggle" aria-label="${LP.paused ? "Play" : "Pause"}">${filled(LP.paused ? "play" : "pause")}</button>
        <button class="p-button p-mini-expand" data-lv-p="expand" aria-label="Open the player" title="Open the player">${icon("expand")}</button>
        <button class="p-button" data-lv-p="stop" aria-label="${stop}" title="${group ? stop : "Stop watching: frees the connection"}">${icon("close")}</button>
        ${p && !LP.state ? `<span class="p-mini-progress" aria-hidden="true"><span style="width:${pct}%"></span></span>` : ""}
      </div>
      <p class="p-sr" aria-live="polite" data-lv-live></p>`;
    drawSeek();
    drawNotice();
    if (LP.panel === "guide") lp.querySelector(".lv-pg-row.is-here")?.scrollIntoView({ block: "center" });
  }
  // The region is looked up when it speaks: a save from a dialog redraws the player first.
  function say(t) {
    const l = lp.querySelector("[data-lv-live]");
    if (l) l.textContent = "";
    setTimeout(() => {
      const n = lp.querySelector("[data-lv-live]");
      if (n) n.textContent = t;
    }, 150);
  }
  // The buffer as a bar: what's held, where you are, and how far behind live.
  function drawSeek() {
    const group = casts.get(LP.group);
    if (group?.channel) {
      group.behind = LP.behind;
      group.paused = LP.paused;
    }
    const bar = lp.querySelector(".lv-bar-live");
    if (!bar) return;
    const full = 300,
      held = LP.buffer,
      at = held - LP.behind;
    const startPct = ((full - held) / full) * 100,
      posPct = ((full - LP.behind) / full) * 100;
    bar.querySelector(".lv-empty-buf").style.width = startPct + "%";
    bar.querySelector(".p-buffered").style.cssText = `left:${startPct}%;width:${100 - startPct}%`;
    bar.querySelector(".p-played").style.cssText = `left:${startPct}%;width:${posPct - startPct}%`;
    bar.querySelector(".p-thumb").style.left = posPct + "%";
    bar.setAttribute("aria-valuemax", held);
    bar.setAttribute("aria-valuenow", at);
    bar.setAttribute("aria-valuetext", LP.behind < 2 ? "Live" : `${spokenS(LP.behind)} behind live`);
    lp.querySelector(".lv-buf-label").textContent =
      held < full ? `${fmtS(held)} held` : `${Math.round(full / 60)} min back`;
    const live = lp.querySelector(".lv-liveness");
    const behind = LP.behind >= 2;
    live.innerHTML = behind
      ? `<span class="lv-behind">${fmtS(LP.behind)} behind</span><button type="button" class="lv-tolive" data-lv-p="live" title="Back to live (E)">${icon("toLive")}Back to live</button>`
      : `<span class="lv-islive"><i aria-hidden="true"></i>Live</span>`;
    lp.classList.toggle("is-behind", behind);
    // The small player says the same: Live, or how far behind, with Back to live beside it.
    // A card that came over changes not saved waits: its sign, until the player's opened.
    const ms = lp.querySelector(".lv-mini-state");
    if (ms && LP.state && LP.state !== "switching")
      ms.innerHTML = `<span class="lv-mini-not">${icon("alert")}<span>Not playing</span></span>`;
    else if (ms) {
      ms.innerHTML = behind
        ? `<span class="lv-behind">${fmtS(LP.behind)} behind</span>`
        : `<span class="lv-islive"><i aria-hidden="true"></i>Live</span>`;
      lp.querySelector(".lv-mini-tolive").hidden = !behind;
    }
    lp.querySelector('[data-lv-p="fwd10"]')?.setAttribute("aria-disabled", String(!behind));
  }
  // Play goes to one of the account's own players, which takes no channel.
  const notSentLine = () =>
    `Channels can’t be sent to ${LP.notSentTo ?? (devices.find((d) => d[1] === "Bosh player") ?? devices[0])[0]}, so this one plays here.`;
  // Play sent somewhere while a channel plays here: it moves there, or stays and says why at once where channels can't go (a solo Bosh player).
  window.livePlaceChosen = (i) => {
    if (lp.hidden || LP.cast !== null || LP.state) return;
    if (window.playGroups.name(i)) {
      location.hash = "#live/watch/" + LP.ch + "/on-" + i;
      return;
    }
    if (canCastLive(i)) return moveToDevice(i);
    LP.notSent = true;
    LP.notSentTo = destinationName(i);
    drawNotice();
    announce(notSentLine());
    clearTimeout(LP.notSentFor);
    LP.notSentFor = setTimeout(() => {
      LP.notSent = false;
      drawNotice();
    }, 8000);
  };
  // This browser joins a group's film: the channel playing here ends.
  window.liveStopHere = () => {
    if (LP.cast === null) closePlayer(LP.mini ? null : lastLive);
  };
  function drawNotice() {
    const n = lp.querySelector(".lv-failover");
    if (!n) return;
    for (const said of lp.querySelectorAll(".lv-notsent")) {
      said.hidden = !LP.notSent;
      said.textContent = notSentLine();
    }
    n.hidden = !LP.failedOver;
    n.innerHTML = LP.failedOver
      ? `<p>${icon("swap")}<span><strong>Switched to another feed.</strong> Northwind IPTV’s stopped, so this is Seven from your HDHomeRun, at the same place.</span></p>`
      : "";
  }
  function neighbor(c, step) {
    const list = visibleChannels()
      .slice()
      .sort((a, b) => parseFloat(a.num) - parseFloat(b.num));
    const i = list.indexOf(c);
    return list[(i + step + list.length) % list.length];
  }
  /* ---------- Casting a channel ---------- */

  // The server casts (casting.md → Live TV). A channel on a device is a viewer of
  // this profile's: it joins a tuner or takes a free connection, and never takes one
  // over. The device plays from live, with no pause or seek, and while it plays this
  // player is its remote. Uses index.html's devices, casts, selectedDevice and updateDevices.
  function isTV() {
    return document.documentElement.classList.contains("tv");
  }
  function devName(i) {
    return destinationName(i);
  }
  function devKind(i) {
    return devices[i][1];
  }
  // Google Cast devices take volume from the server; AirPlay keeps it to itself (casting.md → The cast session).
  function hasVolume(i) {
    return devKind(i) === "Google Cast";
  }
  // The account's own players keep a pause buffer of their own.
  function ownPlayer(i) {
    return devKind(i) === "Bosh player";
  }
  function canCastLive(i) {
    return !!devices[i] && !ownPlayer(i);
  }
  // The device playing this channel for this profile, if any.
  function castOf(id) {
    for (const [i, k] of casts) if (k.live === id && !k.stopped) return i;
    return null;
  }
  // Where Play (and Watch) go: a device, or null for this browser.
  function playsTo() {
    return canCastLive(selectedDevice) || window.playGroups.name(selectedDevice) ? selectedDevice : null;
  }
  // Another channel from the player stays where this one plays: on the remote's device, or here (even while Play goes to a device).
  function staySuffix() {
    if (LP.group != null) return "/on-" + LP.group;
    return LP.cast !== null ? "/on-" + LP.cast : playsTo() !== null ? "/here" : "";
  }
  // Cinema Classics has no connection free (Northwind IPTV's two are in use), so a cast of it is refused until someone takes one over.
  const tookOver = new Set();
  // Each device's own volume and mute, as the server reads them from it (not this browser's).
  const DEV_VOL = new Map();
  const devVolume = (i) => {
    if (!DEV_VOL.has(i)) DEV_VOL.set(i, { vol: 40, muted: false });
    return DEV_VOL.get(i);
  };
  const noConnFor = (c) => c.id === "classics" && !tookOver.has(c.id);
  const devIcon = (i) => (devices[i][2] === "TV" ? icon("tv") : icon("computer"));
  const playingOn = (i) => (castOn(i)?.stopped ? "" : castMenuPlaying(i));
  // stopped: why it did, for a cast that stays listed until dismissed.
  function startCast(id, i, stopped) {
    window.playGroups.release([i]);
    casts.set(i, {
      title: ["live:" + id, `${chLabel(chById(id))} · Live`],
      spec: "live:" + id,
      paused: false,
      live: id,
      stopped,
    });
    updateDevices();
  }
  // A device takes a moment to start a channel: the remote says so, then what plays.
  function castStarting(id, i, hold) {
    startCast(id, i);
    LP.changing = true;
    clearTimeout(LP.changeT);
    if (hold) return;
    LP.changeT = setTimeout(() => {
      LP.changing = false;
      // Only the middle changes, so focus, an open panel and the shortcuts stay as they are.
      if (!lp.hidden && LP.cast === i && LP.ch === id) {
        lp.classList.remove("is-starting");
        const box = lp.querySelector(".lv-onair-box");
        if (box) box.innerHTML = onairInner();
        say(`${chById(id).name} is playing on ${devName(i)}.`);
      }
    }, 1600);
  }
  function watchLabel(c) {
    const on = castOf(c.id),
      to = playsTo(),
      name = `${esc(c.num)} ${spoken(c)}`;
    if (on !== null) return `${name}, playing on ${esc(devName(on))}: open its remote${c.offline ? ", Offline" : ""}`;
    return `Watch ${name}${to !== null ? ` on ${esc(devName(to))}` : ""}${c.offline ? ", offline" : ""}`;
  }
  // The program dialog's Watch: where Play goes, with a ▾ for just this time, as a work's Play has.
  function watchButton(c) {
    const on = castOf(c.id),
      to = playsTo();
    if (on !== null)
      return `<a class="lv-btn primary" href="#live/watch/${c.id}" data-lv-go>${icon("cast")}Open ${esc(possessive(devName(on), "’"))} remote</a>`;
    const main = `<a class="lv-btn primary" href="#live/watch/${c.id}${to !== null ? "/on-" + to : ""}" data-lv-go>${icon(to !== null ? "cast" : "play")}Watch${to !== null ? ` on ${esc(devName(to))}` : ""}</a>`;
    if (!devices.some((_, i) => !ownPlayer(i))) return main;
    return `<span class="lv-split">${main}<button type="button" class="lv-btn primary lv-split-more" popovertarget="lv-watch-where" aria-label="More ways to watch" title="More ways to watch">${icon("down")}</button></span>
      <div class="flyout more-menu where-menu lv-where" id="lv-watch-where" popover aria-label="Where to watch">
        <p class="menu-head">Just this time</p>
        <a href="#live/watch/${c.id}/here" data-lv-go>${icon("computer")}<span>Watch here<small>This browser, with pause and rewind${playingOn(null)}</small></span></a>
        ${devices.map(([name, kind], i) => (ownPlayer(i) ? "" : `<a href="#live/watch/${c.id}/on-${i}" data-lv-go>${devIcon(i)}<span>Watch on ${esc(name)}<small>${esc(kind)}${playingOn(i)}</small></span></a>`)).join("")}
        <div class="where-default"><p>Play goes to <strong>${selectedDevice === null ? "This browser" : esc(devName(selectedDevice))}</strong></p><button type="button" data-lv-where-change aria-label="Change where Play goes">Change</button></div>
      </div>`;
  }
  // The player's cast button: Watch on another device; on the remote, the device it plays on.
  function castButton() {
    const open = `aria-expanded="${LP.panel === "cast"}" aria-controls="lv-cast"`;
    if (LP.cast === null)
      return `<button class="p-button p-castbtn" data-lv-p="cast" aria-label="Watch on another device" title="Watch on another device" ${open}>${icon("cast")}</button>`;
    const d = esc(devName(LP.cast));
    return `<button class="p-button p-castbtn is-on" data-lv-p="cast" aria-label="Playing on ${d}: choose where it plays" title="Playing on ${d}" ${open}>${icon("cast")}<span>${d}</span></button>`;
  }
  function castPanel(c) {
    const here = LP.cast === null;
    const hint = here
      ? LP.behind >= 2
        ? `It plays from live there, so the ${fmtS(LP.behind)} you’re behind is skipped. Pause and rewind stay in this browser.`
        : "It plays from live there. Pause and rewind stay in this browser."
      : `Watching here stops ${esc(devName(LP.cast))} and plays from live, with pause and rewind.`;
    return `<div class="p-panel p-castpanel" id="lv-cast" role="dialog" aria-labelledby="lv-cast-h" ${LP.panel === "cast" ? "" : "hidden"}>
      <div class="p-view-head p-sheet-head"><h2 id="lv-cast-h">Watch ${esc(c.name)} on</h2><button class="p-quiet p-done" data-lv-p="panel-close">Done</button></div>
      <p class="p-hint">${hint}</p>
      <div class="p-rows">
        <button class="p-row" data-lv-cast-to="here" aria-pressed="${here}">${icon("computer")}<span>This browser<small>${here ? "Playing here" : `With pause and rewind${playingOn(null)}`}</small></span>${here ? icon("check", "p-castcheck") : ""}</button>
        ${devices.map(([name, kind], i) => (ownPlayer(i) ? "" : `<button class="p-row" data-lv-cast-to="${i}" aria-pressed="${LP.cast === i}">${devIcon(i)}<span>${esc(name)}<small>${esc(kind)}${LP.cast === i ? ` · Playing ${esc(c.name)}` : playingOn(i)}</small></span>${LP.cast === i ? icon("check", "p-castcheck") : ""}</button>`)).join("")}
      </div></div>`;
  }
  // Choosing where in the player's panel: like the top bar's choice, it moves the channel there and makes it where Play goes.
  function chooseWhere(v) {
    const i = v === "here" ? null : Number(v);
    if (i === LP.cast) {
      LP.panel = "";
      drawPlayer();
      lp.querySelector('[data-lv-p="cast"]')?.focus();
      return;
    }
    if (i === null) moveHere(true);
    else moveToDevice(i);
    lp.querySelector('[data-lv-p="cast"]')?.focus();
  }
  function moveToDevice(i) {
    const c = chById(LP.ch),
      from = LP.cast;
    // From one device to another: the first stops as the second starts. From here: this browser's viewer ends as the device's starts, joining its tuner, so it needs no connection of its own.
    if (from !== null) casts.delete(from);
    selectedDevice = i;
    LP.cast = i;
    LP.panel = "";
    LP.paused = false;
    LP.behind = 0;
    LP.state = "";
    castStarting(c.id, i);
    drawPlayer();
    say(`${c.name} is starting on ${devName(i)}. This player is its remote now.`);
  }
  function moveHere(panel) {
    const c = chById(LP.ch),
      was = LP.cast;
    // One thing plays here at a time: a film's small player stops for the channel.
    document.querySelector('section.player.mini:not(.lv-player) [data-p="close"]')?.click();
    // The film's stop takes the page's full-player class; this player is still full.
    if (!LP.mini) document.body.classList.add("player-full");
    // Like the top bar's choice, This browser in the panel makes it where Play goes; Watch here (the bar's, a card's) changes that only if Play went to that device.
    casts.delete(was);
    if (panel || selectedDevice === was) selectedDevice = null;
    LP.cast = null;
    LP.changing = false;
    clearTimeout(LP.changeT);
    LP.panel = "";
    LP.state = "";
    // Joining the running tuner starts at live, with its buffer behind it (live.md → Pausing and rewinding).
    LP.behind = 0;
    LP.paused = false;
    clearInterval(LP.timer);
    LP.timer = setInterval(tick, 1000);
    updateDevices();
    drawPlayer();
    say(`${c.name} is playing here, from live. ${devName(was)} stopped.`);
  }
  // The live player as a device's remote.
  function openRemote(c, to, sample) {
    const k = casts.get(to),
      plays = k?.live === c.id && !k.stopped;
    // A start still under way on this device carries on; anything else starts fresh.
    const pending = plays && LP.changing && LP.cast === to && LP.ch === c.id && !sample.startsWith("cast-");
    if (!pending) {
      clearTimeout(LP.changeT);
      LP.changing = false;
    }
    // Only the classes this player set: a film's small player may be keeping the corner.
    if (LP.mini) document.body.classList.remove("has-mini");
    LP.mini = false;
    LP.ch = c.id;
    LP.cast = to;
    LP.state = "";
    LP.panel = "";
    LP.paused = false;
    LP.behind = 0;
    LP.failedOver = false;
    LP.smallHolds = false;
    LP.startHolds = false;
    LP.notice = "";
    LP.madeWay = sample === "cast-made-way";
    clearInterval(LP.timer);
    if (!S.recent.includes(c.id)) S.recent = [c.id, ...S.recent].slice(0, 6);
    if (["cast-taken-over", "cast-taken-back", "cast-offline", "cast-lost", "cast-change-failed"].includes(sample)) {
      LP.changing = false;
      LP.state = sample;
      startCast(c.id, to, stopWhy(c, sample));
    }
    // Refused: nothing is sent, and the device keeps playing what it was.
    else if (c.offline) LP.state = "offline";
    else if (noConnFor(c)) LP.state = "no-connection";
    else if (sample === "cast-changing") castStarting(c.id, to, true);
    // It plays on, as Stop (or Watch here) didn't stop it: the remote stays and says why (the client, for 8 seconds).
    else if (sample === "cast-stop-failed") {
      startCast(c.id, to);
      LP.notice = "Can’t reach the server. Check that it’s running, then try again.";
      say(LP.notice);
    } else if (!plays) castStarting(c.id, to);
    document.body.classList.add("player-full");
    lp.hidden = false;
    drawPlayer();
    // A card's first focus is its way on, never Take over; otherwise the cast button, which says where it plays.
    setTimeout(() =>
      (LP.state
        ? lp.querySelector(".p-card-actions .p-action") || lp.querySelector(".p-card-actions a")
        : lp.querySelector('[data-lv-p="cast"]')
      )?.focus(),
    );
  }
  // Only the viewer, or an administrator, takes over; when Simon (an administrator) is the viewer, it was Simon on another device.
  function takerSelf() {
    return mock.profile.id === "simon";
  }
  function stopWhy(c, s) {
    return {
      "cast-taken-over": takerSelf()
        ? "You took over its connection on the Living Room TV"
        : "Simon took over its connection",
      "cast-taken-back": "The channel’s provider needed the connection",
      "cast-offline": `${c.name} went off air`,
      "cast-lost": "Bosh lost touch with it",
      "cast-change-failed": "Nine didn’t start, and it couldn’t go back",
    }[s];
  }
  function drawRemote() {
    const c = chById(LP.ch),
      p = onNow(c),
      n = p && nextOf(c, p),
      i = LP.cast,
      d = esc(devName(i));
    const up = neighbor(c, 1),
      down = neighbor(c, -1),
      rec = p && isRecorded(p);
    const pct = p ? Math.round(((NOW - p.at) / p.len) * 100) : 0;
    const dv = devVolume(i);
    lp.className =
      "player lv-player is-remote" +
      (LP.mini ? " mini" : "") +
      (LP.state ? " is-blocked" : "") +
      (LP.changing ? " is-starting" : "");
    if (LP.mini) lp.removeAttribute("role");
    else lp.setAttribute("role", "main");
    const was = LP.state.startsWith("cast-");
    const card =
      LP.state && LP.panel !== "guide"
        ? blockCard(c, p).replace(
            /^(<div class="p-card[^>]*>)/,
            `$1<p class="lv-card-for">${icon("cast")}${was ? "Was on" : "For"} ${d}</p>`,
          )
        : "";
    // Said once, where the pause buffer's bar would be: what the device can't do, and the way to it.
    const note = ownPlayer(i) ? `Pause and rewind on ${d} itself.` : `${d} plays from live, with no pause or rewind.`;
    lp.innerHTML = `
      <div class="p-frame lv-castframe">${workOf(p) ? frameFor(c, p) : ""}<span class="lv-castframe-mark" aria-hidden="true">${icon("cast")}<span>${d}</span></span></div>
      <div class="p-scrim" aria-hidden="true"></div>
      <div class="p-top">
        <button class="p-button" data-lv-p="leave" aria-label="${LP.state ? "Back to the guide" : `Leave the remote (${d} keeps playing)`}" title="${LP.state ? "Back to the guide" : "Leave the remote"}">${icon(LP.state ? "left" : "minimize")}</button>
        <div class="p-titles lv-ptitles">${logo(c)}<div><h1><span class="lv-program-title" dir="auto">${esc(p?.title || c.name)}</span>${rec ? ` <span class="lv-prec">${recMark(recNow(p) ? "Recording" : "Will record")}</span>` : ""}</h1><p>${namesLine(dotted(channelled(c), p && linedUp(progLine(p)), p && [span(p.at, p.at + p.len)]))}</p></div></div>
        ${LP.state ? "" : castButton()}
        <button class="p-button" data-lv-p="help" aria-label="Keyboard shortcuts" title="Keyboard shortcuts (?)">${icon("keyboard")}</button>
        ${LP.state ? "" : `<button class="p-button" data-lv-p="stop" aria-label="Stop ${esc(c.name)} on ${d}" title="Stop on ${d}: frees the connection">${icon("stop")}</button>`}
      </div>
      <div class="p-center lv-onair">
        <div class="lv-onair-box">${onairInner()}</div>
      </div>
      <div class="p-cornered lv-cornered"><p class="p-notice"${LP.notice ? "" : " hidden"}>${esc(LP.notice)}</p></div>
      <div class="p-bottom">
        <div class="lv-castbar">
          <span class="lv-islive"><i aria-hidden="true"></i>Live</span>
          <p class="lv-castnote">${note}</p>
          ${ownPlayer(i) ? "" : `<button type="button" class="lv-tolive lv-castnote-btn" data-lv-p="here">${icon("play")}Watch here to pause</button>`}
        </div>
        ${p ? `<div class="lv-prog" aria-hidden="true"><span>${clock(p.at)}</span><span class="lv-prog-bar"><i style="width:${pct}%"></i></span><span>${clock(p.at + p.len)}</span>${n ? `<span class="lv-next">${namesLine(["Next: ", named(n.title)])}</span>` : ""}</div><p class="p-sr">${esc(p.title)} ends at ${clock(p.at + p.len)}, ${p.at + p.len - NOW} minutes left.${n ? ` Next: ${esc(n.title)}.` : ""}</p>` : ""}
        <div class="p-controls">
          <div class="p-group">
            <button class="p-button" data-lv-p="ch-up" aria-label="Channel up on ${d}: ${esc(chLabel(up))}" title="Channel up: ${esc(chLabel(up))} (Page Up)">${icon("chUp")}</button>
            <button class="p-button" data-lv-p="ch-down" aria-label="Channel down on ${d}: ${esc(chLabel(down))}" title="Channel down: ${esc(chLabel(down))} (Page Down)">${icon("chDown")}</button>
            ${hasVolume(i) ? `<span class="lv-sep" aria-hidden="true"></span><div class="p-volume lv-castvol"><button class="p-button" data-lv-p="mute" aria-label="Mute ${d}" aria-pressed="${!!dv.muted}" title="Mute ${d} (M)">${icon("volume")}</button><input type="range" min="0" max="100" value="${dv.muted ? 0 : dv.vol}" aria-label="${possessive(d, "’")} volume" aria-valuetext="${dv.muted ? "Muted" : dv.vol + "%"}"></div>` : ""}
          </div>
          <div class="p-group">
            ${limits().record ? `<button class="p-button lv-recbtn${rec ? " is-on" : ""}" data-lv-p="record" aria-label="${rec ? "Recording: options" : "Record"}" title="Record (R)" aria-expanded="${LP.panel === "record"}" aria-controls="lv-record">${icon("rec")}</button>` : ""}
            <button class="p-button" data-lv-p="guide" aria-label="Guide" title="Guide (G)" aria-expanded="${LP.panel === "guide"}" aria-controls="lv-pguide">${icon("guide")}</button>
          </div>
        </div>
      </div>
      ${recordPanel(c, p)}
      ${playerGuide(c)}
      ${castPanel(c)}
      <div class="p-overlay"${card ? "" : " hidden"}>${card}</div>
      ${helpDialog()}
      <div class="p-mini-bar lv-mini-bar">
        <button class="p-mini-open" data-lv-p="expand"><span class="p-sr">Open the remote: </span><strong dir="auto">${esc(LP.state ? c.name : p?.title || c.name)}</strong><small>${LP.state ? `<span class="lv-mini-not">${icon("alert")}<span>Not playing on ${d}</span></span>` : `${icon("cast", "lv-mini-cast")}<span>${namesLine([...channelled(c), " · on ", named(devName(LP.cast))])}</span>`}</small>${LP.notice ? `<small class="p-mini-said">${esc(LP.notice)}</small>` : ""}</button>
        <button class="p-button p-mini-expand" data-lv-p="expand" aria-label="Open the remote" title="Open the remote">${icon("expand")}</button>
        <button class="p-button" data-lv-p="stop" ${LP.state ? 'aria-label="Close the remote" title="Close the remote"' : `aria-label="Stop ${esc(c.name)} on ${d}" title="Stop on ${d}: frees the connection"`}>${icon(LP.state ? "close" : "stop")}</button>
        ${p && !LP.state ? `<span class="p-mini-progress" aria-hidden="true"><span style="width:${pct}%"></span></span>` : ""}
      </div>
      <p class="p-sr" aria-live="polite" data-lv-live></p>`;
    const vol = lp.querySelector(".lv-castvol input");
    if (vol)
      vol.oninput = () => {
        const v = devVolume(i);
        v.muted = vol.value === "0";
        if (!v.muted) v.vol = Number(vol.value);
        vol.setAttribute("aria-valuetext", v.muted ? "Muted" : `${vol.value}%`);
        lp.querySelector('.lv-castvol [data-lv-p="mute"]').setAttribute("aria-pressed", v.muted);
      };
    if (LP.panel === "guide") lp.querySelector(".lv-pg-row.is-here")?.scrollIntoView({ block: "center" });
  }
  function onairInner() {
    const c = chById(LP.ch),
      i = LP.cast;
    return `${LP.changing ? '<svg class="p-card-spinner lv-onair-spin" viewBox="0 0 48 48" aria-hidden="true"><circle cx="24" cy="24" r="20"/></svg>' : icon("cast", "lv-onair-icon")}
          <p class="lv-onair-kicker">${LP.changing ? `Starting ${esc(chLabel(c))} on` : "Playing on"}</p>
          <p class="lv-onair-device">${esc(devName(i))}</p>
          <p class="lv-onair-kind">${esc(devKind(i))}</p>`;
  }
  function helpDialog() {
    const remote = LP.cast !== null,
      d = remote ? esc(devName(LP.cast)) : "";
    const keys = remote
      ? [
          ["<kbd>Page Up</kbd> and <kbd>Page Down</kbd>", `Channel up or down on ${d}`],
          ["<kbd>G</kbd>", "The guide: a channel chosen there plays on " + d],
          ["<kbd>R</kbd>", "Record"],
          ...(hasVolume(LP.cast) ? [["<kbd>M</kbd>", `Mute ${d}`]] : []),
          ["<kbd>Esc</kbd>", `Close a panel, or leave the remote: ${d} keeps playing`],
        ]
      : [
          ["<kbd>Space</kbd> or <kbd>K</kbd>", "Pause, or play from where you paused"],
          [
            "<kbd>J</kbd> and <kbd>L</kbd>, or <kbd>←</kbd> and <kbd>→</kbd>",
            "Back or forward 10 seconds, within the pause buffer",
          ],
          ["<kbd>E</kbd>", "Back to live"],
          ["<kbd>Page Up</kbd> and <kbd>Page Down</kbd>", "Channel up or down"],
          ["<kbd>G</kbd>", "The guide over the picture"],
          ["<kbd>R</kbd>", "Record"],
          ["<kbd>F</kbd>", "Full screen"],
          ["<kbd>M</kbd>", "Mute"],
          ["<kbd>Esc</kbd>", "Close a panel, or leave the player: it keeps playing small"],
        ];
    return `<div class="p-help" role="dialog" aria-modal="true" aria-labelledby="lv-help-title" hidden><div class="p-help-card"><div class="p-view-head"><h2 id="lv-help-title">Keyboard shortcuts</h2><button class="p-button" data-lv-p="help-close" aria-label="Close keyboard shortcuts">${icon("close")}</button></div>
        <dl class="p-keys">${keys.map(([k, x]) => `<div><dt>${k}</dt><dd>${x}</dd></div>`).join("")}</dl>${remote && !ownPlayer(LP.cast) ? `<p class="p-hint lv-help-note">${d} plays from live: Space, K, J, L and E pause and rewind only when you watch here.</p>` : ""}</div></div>`;
  }
  // Why a cast stopped (casting.md → Live TV: a connection taken back or taken over stops the device, and the caster's web client says why).
  function castStopCard(c, s) {
    const d = esc(devName(LP.cast));
    if (s === "cast-taken-over")
      return `<div class="p-card" role="alert">${icon("swap", "lv-card-icon")}<h2>${takerSelf() ? "You took over the connection on the Living Room TV" : "Simon took over the connection"}</h2><p>Seven stopped on ${d}, because ${takerSelf() ? "you" : "Simon"} took its connection for Cinema Classics. Northwind IPTV plays only 2 channels at once; channels from your HDHomeRun still play.</p><div class="p-card-actions"><a class="p-action" href="#live/watch/seven/on-${LP.cast}">${icon("cast")}Watch 7.1 Seven on ${d}</a><a class="p-quiet" href="#live">The guide</a></div></div>`;
    if (s === "cast-taken-back")
      return `<div class="p-card" role="alert">${icon("swap", "lv-card-icon")}<h2>The channel’s provider needed the connection</h2><p>${d} stopped. ${esc(c.name)} came from a server that shares its channels with this one, and it needed the connection for its own home. No other feed of ${esc(c.name)} is free.</p><div class="p-card-actions"><button class="p-action" data-lv-p="pick">${icon("guide")}Choose another channel</button><a class="p-quiet" href="#live">The guide</a></div></div>`;
    if (s === "cast-change-failed")
      return `<div class="p-card" role="alert">${icon("offline", "lv-card-icon")}<h2>Nine didn’t start on ${d}</h2><p>${esc(c.name)} stopped on ${d} to make way for Nine, which didn’t start.</p><div class="p-card-actions"><a class="p-action" href="#live/watch/${c.id}/on-${LP.cast}">${icon("cast")}Watch ${esc(chLabel(c))} on ${d}</a><a class="p-quiet" href="#live">The guide</a></div></div>`;
    if (s === "cast-offline")
      return `<div class="p-card" role="alert">${icon("offline", "lv-card-icon")}<h2>${esc(c.name)} went off air</h2><p>${d} stopped, as none of ${esc(possessive(c.name, "’"))} feeds is playing. Bosh tries them again in the background, and it’s back in the guide when one plays.</p><div class="p-card-actions"><button class="p-action" data-lv-p="ch-up">${icon("chUp")}Next channel on ${d}</button><a class="p-quiet" href="#live">The guide</a></div></div>`;
    return `<div class="p-card" role="alert">${icon("cast", "lv-card-icon")}<h2>${d} stopped playing</h2><p>Bosh lost touch with it: it may have been turned off, or another app took over its screen. ${esc(c.name)} is still on.</p><div class="p-card-actions"><button class="p-action" data-lv-p="recast">${icon("cast")}Play on ${d} again</button><button class="p-quiet" data-lv-p="here">Watch here</button><a class="p-quiet" href="#live">The guide</a></div></div>`;
  }
  // The remote's own actions; false hands the action to the player's.
  function remoteAct(a, c) {
    const i = LP.cast,
      d = devName(i);
    switch (a) {
      case "toggle":
      case "back10":
      case "fwd10":
      case "live":
        if (ownPlayer(i)) {
          say(`Pause and rewind on ${d} itself.`);
          return true;
        }
        say(`${d} plays from live, with no pause or rewind. To pause, choose Watch here.`);
        return true;
      case "mute": {
        if (!hasVolume(i)) {
          say(`${d} keeps its volume to itself: use its own remote.`);
          return true;
        }
        const v = devVolume(i);
        v.muted = !v.muted;
        const vol = lp.querySelector(".lv-castvol input");
        if (vol) {
          vol.value = v.muted ? 0 : v.vol;
          vol.setAttribute("aria-valuetext", v.muted ? "Muted" : `${v.vol}%`);
        }
        lp.querySelector('.lv-castvol [data-lv-p="mute"]')?.setAttribute("aria-pressed", v.muted);
        say(v.muted ? `${d} muted.` : `${possessive(d, "’")} sound on.`);
        return true;
      }
      case "here":
        moveHere();
        lp.querySelector('[data-lv-p="toggle"]')?.focus();
        return true;
      case "recast":
        LP.state = "";
        castStarting(c.id, i);
        drawPlayer();
        say(`Starting ${c.name} on ${d}.`);
        lp.querySelector('[data-lv-p="cast"]')?.focus();
        return true;
      case "take": {
        tookOver.add(c.id);
        LP.state = "";
        const from = chById(LP.smallHolds ? "field1" : "world").name;
        LP.smallHolds = false;
        LP.startHolds = false;
        castStarting(c.id, i);
        drawPlayer();
        say(`Took over the connection from ${from}. Starting ${c.name} on ${d}.`);
        lp.querySelector('[data-lv-p="cast"]')?.focus();
        return true;
      }
      case "stop": {
        const name = c.name,
          wasMini = LP.mini,
          waits = LP.state;
        closePlayer(wasMini ? null : lastLive);
        if (wasMini) view.focus({ preventScroll: true });
        // With a card waiting it closes: the device keeps what it plays.
        if (waits) return true;
        casts.delete(i);
        updateDevices();
        announce(`Stopped ${name} on ${d}.`);
        return true;
      }
    }
    return false;
  }
  // Channel up or down from the cast menu: past the one the last press the same way came to, which the device couldn't play.
  const stepFrom = (k, way) =>
    neighbor(chById(k.tried?.way === way && k.tried.on === k.live ? k.tried.to : k.live), way);
  // The cast menu's Now playing, for a channel: its mark, live (no pause), channel up and down, Stop, and what's next with the way to its remote.
  window.liveCastRow = (i, k) => {
    const c = chById(k.live);
    if (!c) return "";
    const d = esc(devName(i));
    if (k.stopped)
      return `<div class="cast-now lv-cast-now is-stopped">${logo(c)}<p><strong>${d}</strong><small>Stopped · ${esc(k.stopped)}</small></p><button type="button" data-lv-cast-dismiss="${i}" aria-label="Dismiss: ${d} stopped" title="Dismiss">${icon("close")}</button></div>`;
    const p = onNow(c),
      n = p && nextOf(c, p),
      up = stepFrom(k, 1),
      down = stepFrom(k, -1);
    const pct = p ? Math.round(((NOW - p.at) / p.len) * 100) : 0;
    return `<div class="cast-now lv-cast-now">${logo(c)}<p><strong>${d}</strong><small>${namesLine([{ html: `<span class="lv-cast-live"><i aria-hidden="true"></i>Live</span>` }, " · ", ...channelled(c)])}</small>${p ? `<small>${namesLine([named(p.title), ` · ${p.at + p.len - NOW} min left`])}</small>` : ""}${p ? `<span class="lv-cast-prog" aria-hidden="true"><i style="width:${pct}%"></i></span>` : ""}</p>
      <a class="cast-next lv-cast-remote" href="#live/watch/${c.id}/on-${i}" aria-label="Open the remote for ${d}${n ? `. Next on ${esc(c.name)}: ${esc(n.title)} at ${clock(n.at)}` : ""}"><span>Remote</span>${icon("right", "lv-cast-go")}</a>
      <button type="button" data-lv-cast-ch="1" data-dev="${i}" aria-label="Channel up on ${d}: ${esc(chLabel(up))}" title="Channel up: ${esc(chLabel(up))}">${icon("chUp")}</button><button type="button" data-lv-cast-ch="-1" data-dev="${i}" aria-label="Channel down on ${d}: ${esc(chLabel(down))}" title="Channel down: ${esc(chLabel(down))}">${icon("chDown")}</button><button type="button" data-lv-cast-stop="${i}" aria-label="Stop ${esc(c.name)} on ${d}" title="Stop">${icon("stop")}</button>
      ${k.note ? `<p class="lv-cast-note" role="status">${k.note}</p>` : ""}</div>`;
  };
  devicePicker.addEventListener(
    "click",
    (e) => {
      const b = e.target.closest("button, a");
      if (!b) return;
      // The remote, from the menu: the menu closes as the player opens.
      if (b.matches(".lv-cast-remote")) {
        devicePicker.hidePopover();
        return;
      }
      const chB = b.closest("[data-lv-cast-ch]"),
        stopB = b.closest("[data-lv-cast-stop]"),
        dis = b.closest("[data-lv-cast-dismiss]");
      if (chB) {
        e.stopPropagation();
        const i = Number(chB.dataset.dev),
          k = casts.get(i),
          c = chById(k.live),
          way = Number(chB.dataset.lvCastCh),
          to = stepFrom(k, way);
        // A channel that can't start leaves the device on the one it plays (casting.md: a cast that fails leaves the old playing).
        if (to.offline || noConnFor(to)) {
          k.tried = { way, to: to.id, on: k.live };
          k.note = to.offline
            ? `${esc(to.name)} is off air, so ${esc(devName(i))} stays on ${esc(c.name)}.`
            : `No connection free for ${esc(to.name)}, so ${esc(devName(i))} stays on ${esc(c.name)}. <a href="#live/watch/${to.id}/on-${i}" class="lv-cast-why">Who’s using them</a>`;
          updateDevices();
        } else {
          delete k.note;
          // The remote, if open, follows: its address too, so a reload opens the channel now playing.
          if (!lp.hidden && LP.cast === i) {
            LP.ch = to.id;
            castStarting(to.id, i);
            drawPlayer();
            if (!LP.mini) {
              history.replaceState(null, "", `#live/watch/${to.id}/on-${i}`);
              shownHashFix();
            }
          } else startCast(to.id, i);
          announce(`${chLabel(to)} on ${devName(i)}.`);
        }
        devicePicker.querySelector(`[data-lv-cast-ch="${chB.dataset.lvCastCh}"][data-dev="${i}"]`)?.focus();
        return;
      }
      if (stopB) {
        e.stopPropagation();
        const i = Number(stopB.dataset.lvCastStop),
          k = casts.get(i);
        if (!lp.hidden && LP.cast === i) closePlayer(LP.mini ? null : lastLive);
        casts.delete(i);
        updateDevices();
        announce(`Stopped ${chById(k.live).name} on ${devName(i)}.`);
        (
          devicePicker.querySelector('#device-list [aria-pressed="true"]') ||
          devicePicker.querySelector("#device-list button")
        )?.focus();
        return;
      }
      if (dis) {
        e.stopPropagation();
        casts.delete(Number(dis.dataset.lvCastDismiss));
        updateDevices();
        (
          devicePicker.querySelector("#remote button") ||
          devicePicker.querySelector('#device-list [aria-pressed="true"]')
        )?.focus();
        return;
      }
      if (b.closest(".lv-cast-why")) {
        devicePicker.hidePopover();
      }
    },
    true,
  );
  // The remote goes when its cast does (stopped from elsewhere, or a film cast over it); the guide's marks follow.
  let castSig = "";
  window.liveCastsChanged = () => {
    if (!lp.hidden && LP.cast !== null && !LP.state && casts.get(LP.cast)?.live !== LP.ch) closePlayer(null);
    const sig =
      [...casts]
        .filter(([, k]) => k.live && !k.stopped)
        .map(([i, k]) => i + k.live)
        .join() +
      "|" +
      selectedDevice;
    if (sig === castSig) return;
    castSig = sig;
    if (!location.hash.startsWith("#live") || dlg.open || location.hash.startsWith("#live/watch/")) return;
    // Redrawn in place: the guide keeps where it was scrolled both ways, the grid the page's scroll.
    const pageY = document.scrollingElement.scrollTop;
    if (view.querySelector("[data-lv-guide]")) {
      const sc = view.querySelector(".lv-guide-scroll"),
        x = sc?.scrollLeft,
        y = sc?.scrollTop;
      view.innerHTML = guidePage();
      mountGuide(undefined, x);
      const ns = view.querySelector(".lv-guide-scroll");
      if (ns && y) {
        ns.scrollTop = y;
        if (V) fillWindow(true);
      }
    } else if (view.querySelector(".lv-cards")) view.innerHTML = channelsPage();
    document.scrollingElement.scrollTop = pageY;
  };
  // The dialog's ▾: placed under its button. Change opens the cast menu, after the dialog closes (a modal leaves the rest inert).
  document.addEventListener(
    "toggle",
    (e) => {
      if (e.target.id !== "lv-watch-where" || e.newState !== "open") return;
      const m = e.target,
        b = dlg.querySelector(".lv-split-more");
      if (!b) return;
      const zoom = parseFloat(getComputedStyle(document.documentElement).zoom) || 1;
      const rect = b.getBoundingClientRect(),
        r = { top: rect.top / zoom, bottom: rect.bottom / zoom, right: rect.right / zoom },
        w = m.offsetWidth,
        h = m.offsetHeight,
        vw = document.documentElement.clientWidth / zoom,
        vh = document.documentElement.clientHeight / zoom;
      if (matchMedia("(max-width:680px)").matches) {
        m.style.cssText = "";
        return;
      }
      m.style.top = Math.max(12, r.bottom + 8 + h > vh - 12 ? r.top - 8 - h : r.bottom + 8) + "px";
      m.style.left = Math.max(12, Math.min(r.right - w, vw - 12 - w)) + "px";
      m.style.right = "auto";
    },
    true,
  );
  document.addEventListener("click", (e) => {
    if (!e.target.closest("[data-lv-where-change]")) return;
    dlg.close();
    deviceAnchor = document.querySelector(".device-trigger");
    devicePicker.showPopover();
    devicePicker.querySelector('#device-list [aria-pressed="true"]')?.focus();
  });

  // Stopping what records now asks first: what it recorded goes.
  function askStop(p, onConfirm) {
    window.boshAdmin.askFirst({
      title: `Stop recording ${esc(p.title)}?`,
      body: "<p>What it’s recorded so far is deleted, and it isn’t recorded again.</p>",
      confirm: "Stop recording",
      onConfirm,
    });
  }
  function recordPanel(c, p) {
    if (!p || !limits().record) return "";
    const series = (!!workOf(p) && workOf(p).kind === "episode") || /S\d+ E\d+/.test(p.line || "");
    const has = isRecorded(p);
    return `<div class="p-panel lv-recpanel" id="lv-record" role="dialog" aria-label="Record" ${LP.panel === "record" ? "" : "hidden"}>
      <div class="p-view-head p-sheet-head"><h2>Record</h2><button class="p-quiet p-done" data-lv-p="panel-close">Done</button></div>
      ${
        has
          ? `<p class="p-hint">${recMark(recNow(p) ? "Recording now" : "Will record")} ${ruleOf(p) && seesRule(ruleOf(p)) ? `by the “${esc(ruleOf(p).title)}” rule` : ""}, to ${clock(p.at + p.len + (ruleOf(p) && seesRule(ruleOf(p)) ? ruleOf(p).after : 2))}.</p>
        <div class="p-rows"><a class="p-row" href="#live/rule/${ruleOf(p) && seesRule(ruleOf(p)) ? ruleOf(p).id : "new-" + p.id}">${icon("pencil")}${ruleOf(p) && seesRule(ruleOf(p)) ? "Change the rule" : "Recording options"}${icon("right")}</a>${S.recording[p.id] ? `<button class="p-row" data-lv-p="unrecord">${icon("close")}Stop recording this</button>` : ""}</div>`
          : `<div class="p-rows lv-recrows">
          <button class="p-row" data-lv-p="rec-one">${icon("rec")}<span>Record ${NOW > p.at ? "the rest of " : ""}${esc(p.title)}<small>${NOW > p.at ? `The first ${mins(NOW - p.at)} won’t be recorded.` : "Starts now."}</small></span></button>
          ${series ? `<button class="p-row" data-lv-p="rec-series">${icon("series")}<span>The series<small>Every episode of ${esc(p.title)} the guide shows, on any channel</small></span></button>` : ""}
          <a class="p-row" href="#live/rule/new-${p.id}">${icon("pencil")}<span>Options<small>Padding, how many to keep, priority</small></span>${icon("right")}</a>
        </div>`
      }
    </div>`;
  }
  function playerGuide(c) {
    const list = visibleChannels()
      .filter((x) => x.group === c.group || S.favorites.has(x.id))
      .sort((a, b) => S.favorites.has(b.id) - S.favorites.has(a.id) || parseFloat(a.num) - parseFloat(b.num));
    return `<aside class="lv-pguide" id="lv-pguide" aria-labelledby="lv-pguide-h" ${LP.panel === "guide" ? "" : "hidden"}>
      <div class="p-view-head"><h2 id="lv-pguide-h">Guide</h2><span class="lv-pguide-sub">Favorites and ${esc(c.group)} · ${clock(NOW)}</span><a class="p-quiet lv-pg-all" href="#live">The whole guide</a><button class="p-button" data-lv-p="panel-close" aria-label="Close the guide">${icon("close")}</button></div>
      <ol class="lv-pg-list">${list
        .map((x) => {
          const p = onNow(x),
            n = p && nextOf(x, p);
          const pct = p ? Math.round(((NOW - p.at) / p.len) * 100) : 0;
          return `<li><a class="lv-pg-row${x.id === c.id ? " is-here" : ""}" href="#live/watch/${x.id}${staySuffix()}"${x.id === c.id ? ' aria-current="true"' : ""}>${logo(x)}<span class="lv-pg-ch"><b>${esc(x.num)}</b><span class="lv-pg-name" dir="auto">${esc(x.name)}</span>${twinTag(x)}${unseen(x.offline && "Offline")}</span>
          <span class="lv-pg-now"><strong dir="auto">${p ? esc(p.title) : "No guide"}</strong>${p ? `<span class="lv-pg-bar"><i style="width:${pct}%"></i></span>` : ""}</span>
          <span class="lv-pg-next">${n ? namesLine([{ html: `<b>${clock(n.at)}</b>` }, " ", named(n.title)]) : ""}</span>${x.id === c.id ? `<span class="lv-pg-here">${LP.cast !== null ? `On ${esc(devName(LP.cast))}` : "Watching"}</span>` : ""}</a></li>`;
        })
        .join("")}</ol>
    </aside>`;
  }
  // What stops the picture: no connection free, taken over, a channel offline, a feed changing.
  function blockCard(c, p) {
    const s = LP.state;
    if (s.startsWith("cast-")) return castStopCard(c, s);
    if (s === "switching")
      return `<div class="p-card" role="status"><svg class="p-card-spinner" viewBox="0 0 48 48" aria-hidden="true"><circle cx="24" cy="24" r="20"/></svg><h2>Switching to another feed…</h2><p>Northwind IPTV stopped sending ${esc(c.name)}. Bosh is trying its HDHomeRun feed, at the same place.</p></div>`;
    if (s === "offline")
      return `<div class="p-card" role="alert">${icon("offline", "lv-card-icon")}<h2>${esc(c.name)} isn’t on air right now</h2><p>None of its feeds is playing. Bosh tries them again in the background, and it’s back in the guide when one plays.</p>${LP.cast !== null ? `<p class="lv-noconn-note">${esc(devName(LP.cast))} ${LP.madeWay ? "stopped what it was playing to make way for it" : "keeps playing what it was"}.</p>` : ""}<div class="p-card-actions"><button class="p-action" data-lv-p="ch-up">${icon("chUp")}Next channel${LP.cast !== null ? ` on ${esc(devName(LP.cast))}` : ""}</button><a class="p-quiet" href="#live">The guide</a></div></div>`;
    if (s === "taken-over")
      return `<div class="p-card" role="alert">${icon("swap", "lv-card-icon")}<h2>Simon took over this connection</h2><p>They’re watching Cinema Classics, and Northwind IPTV plays only 2 channels at once. Channels from your HDHomeRun still play.</p><div class="p-card-actions"><a class="p-action" href="#live/watch/seven${staySuffix()}">${icon("play")}Watch 7.1 Seven</a><a class="p-quiet" href="#live">The guide</a></div></div>`;
    if (s === "taken-back")
      return `<div class="p-card" role="alert">${icon("swap", "lv-card-icon")}<h2>The channel’s provider needed the connection</h2><p>${esc(c.name)} came from a server that shares its channels with this one, and it needed the connection for its own home. No other feed of ${esc(c.name)} is free.</p><div class="p-card-actions"><a class="p-quiet" href="#live">The guide</a></div></div>`;
    // No connection free: who's using them, and Take over where the rules allow.
    const admin = mock.admin,
      me = mock.profile.id;
    const used = [
      // A small player holds its connection like any other, so it's named and can be taken over.
      LP.smallHolds
        ? { ch: "field1", who: "robin", device: "Kitchen laptop", what: "watching", admin: false, small: true }
        : { ch: "world", who: "robin", device: "Bedroom TV", what: "watching", admin: false, starting: LP.startHolds },
      { ch: "drama", who: "simon", what: "recording", title: "Silo" },
    ];
    // Outside the profile's groups: the connection is listed without its channel.
    const unseenCh = LP.unseenHolds && !admin;
    const rowsHtml = used
      .map((u) => {
        const x = chById(u.ch),
          pr = onNow(x);
        const name =
          u.what === "recording" ? "Recording" : admin || u.who === me ? nameOf(u.who) : "Someone in your home";
        const can = u.what !== "recording" && (u.who === me || (admin && !u.admin));
        const why =
          u.what === "recording"
            ? "A recording is never taken over"
            : can
              ? ""
              : "Only they, or an administrator, can end it";
        if (unseenCh && u.what !== "recording")
          return `<li class="lv-conn"><span class="lv-logo lv-conn-unseen" aria-hidden="true">${icon("tv")}</span><span class="lv-conn-text"><strong>A channel you can’t see</strong><small>${esc(name)}</small><small class="lv-conn-why">${esc(why)}</small></span></li>`;
        return `<li class="lv-conn">${logo(x)}<span class="lv-conn-text"><strong>${esc(chLabel(x))}</strong><small>${u.what === "recording" ? `Recording ${esc(u.title)} until ${clock(pr.at + pr.len + 5)}` : `${esc(name)}${admin ? ` · ${esc(u.device)}` : ""}${u.small ? ", in a small player" : ""}${u.starting ? ", starting the channel" : ` · ${esc(pr.title)}`}`}</small>${why ? `<small class="lv-conn-why">${esc(why)}</small>` : ""}</span>
        ${can ? `<button class="p-quiet lv-take" data-lv-p="take" data-ch="${u.ch}">Take over</button>` : ""}</li>`;
      })
      .join("");
    return `<div class="p-card lv-noconn" role="alert">${icon("alert", "lv-card-icon")}<h2>No connection free for ${esc(c.name)}</h2>
      <p>${esc(c.name)} comes only from Northwind IPTV, which plays 2 channels at once. Both are in use:</p>
      <ul class="lv-conns">${rowsHtml}</ul>
      ${admin ? `<p class="lv-noconn-note">Taking over ${LP.cast !== null ? `plays ${esc(c.name)} on ${esc(devName(LP.cast))}, ` : ""}stops ${LP.smallHolds ? "Robin’s small player" : LP.startHolds ? "Robin’s channel" : "Robin’s picture"}, and tells them why.</p>` : LP.cast !== null ? `<p class="lv-noconn-note">${esc(devName(LP.cast))} keeps playing what it was.</p>` : ""}
      <div class="p-card-actions"><button class="p-action" data-lv-p="pick">${icon("guide")}Choose another channel</button><button class="p-quiet" data-lv-p="retry">Try again</button></div></div>`;
  }
  window.liveGroupControls = (i) => {
    const current = casts.get(i);
    const atLive = current.behind < 2;
    const button = (key, label, symbol) =>
      `<button class="p-button" ${atLive && (key === "fwd10" || (key === "live" && !current.paused)) ? "disabled" : ""} data-group-channel="${key}" data-id="${i}" aria-label="${label}" title="${label}">${symbol ? icon(symbol) : label}</button>`;
    return `<div class="cast-now lv-group-controls">
      ${button("ch-down", "Channel down", "chDown")}${button("back10", "Back 10 seconds", "back10")}
      ${button("live", "Back to live")}${button("fwd10", "Forward 10 seconds", "fwd10")}${button("ch-up", "Channel up", "chUp")}
      </div>`;
  };
  window.stopLiveGroup = (i) => {
    if (LP.group === i && !lp.hidden) closePlayer(LP.mini ? null : lastLive);
  };
  window.liveGroupAction = (i, key) => {
    const session = casts.get(i);
    if (!session?.channel) return;
    if (key === "ch-up" || key === "ch-down") {
      const next = neighbor(chById(session.channel), key === "ch-up" ? 1 : -1);
      session.channel = next.id;
      session.title = [next.id, next.name];
    }
    if (key === "ch-up" || key === "ch-down" || key === "live") {
      session.paused = false;
      session.behind = 0;
    } else if (key === "back10" || key === "fwd10") {
      session.behind = Math.max(0, session.behind + (key === "back10" ? 10 : -10));
    }
    if (LP.group === i && !lp.hidden) {
      LP.paused = session.paused;
      LP.ch = session.channel;
      LP.behind = session.behind;
      drawPlayer();
    }
  };
  function act(a, t) {
    const c = chById(LP.ch),
      p = onNow(c);
    // On the remote, another channel goes to the same device.
    const go = (ch) => {
      location.hash = `#live/watch/${ch.id}${staySuffix()}`;
    };
    if (LP.cast !== null && remoteAct(a, c)) return;
    if (LP.group != null && (a === "ch-up" || a === "ch-down")) {
      window.liveGroupAction(LP.group, a);
      updateDevices();
      return;
    }
    switch (a) {
      case "close":
      case "leave":
        location.hash = lastLive;
        return;
      case "stop": {
        const name = c.name;
        const wasMini = LP.mini;
        if (LP.group != null) {
          endCast(LP.group);
          updateDevices();
        }
        closePlayer(wasMini ? null : lastLive);
        if (wasMini) view.focus({ preventScroll: true });
        announce(`Stopped ${name}. Its connection is free.`);
        return;
      }
      case "expand":
        // A card that waits in the small remote is the one it opens to.
        location.hash = `#live/watch/${LP.ch}${LP.cast !== null ? "/on-" + LP.cast + (LP.state ? "/state-" + LP.state : "") : ""}`;
        return;
      case "toggle":
        LP.paused = !LP.paused;
        if (casts.get(LP.group)?.channel) {
          casts.get(LP.group).paused = LP.paused;
          updateDevices();
        }
        say(
          LP.paused
            ? "Paused. The pause buffer keeps up to 5 minutes."
            : LP.behind >= 2
              ? `Playing, ${spokenS(LP.behind)} behind live.`
              : "Playing live.",
        );
        drawPlayer();
        if (LP.mini) lp.querySelector('.lv-mini-bar [data-lv-p="toggle"]')?.focus();
        return;
      case "back10":
        LP.behind = Math.min(LP.buffer, LP.behind + 10);
        drawSeek();
        return say(`${spokenS(LP.behind)} behind live.`);
      case "fwd10":
        if (LP.behind < 2) return;
        LP.behind = Math.max(0, LP.behind - 10);
        drawSeek();
        return say(LP.behind < 2 ? "Live." : `${spokenS(LP.behind)} behind live.`);
      case "live":
        LP.behind = 0;
        LP.paused = false;
        drawPlayer();
        lp.querySelector(LP.mini ? '.lv-mini-bar [data-lv-p="toggle"]' : '[data-lv-p="toggle"].p-play')?.focus();
        return say("Back to live.");
      case "ch-up":
        return go(neighbor(c, 1));
      case "ch-down":
        return go(neighbor(c, -1));
      case "guide":
      case "record":
      case "cast":
        LP.panel = LP.panel === a ? "" : a;
        drawPlayer();
        (
          lp.querySelector(
            a === "guide"
              ? ".lv-pg-row.is-here"
              : a === "cast"
                ? '#lv-cast [aria-pressed="true"]'
                : "#lv-record .p-row",
          ) || lp.querySelector(`[data-lv-p="${a}"]`)
        )?.focus();
        return;
      // The channel stays blocked: the guide opens over its card, and closing the guide brings the card back.
      case "pick":
        LP.panel = "guide";
        drawPlayer();
        lp.querySelector(".lv-pg-row")?.focus();
        return;
      case "panel-close": {
        const was = LP.panel;
        LP.panel = "";
        drawPlayer();
        lp.querySelector(`[data-lv-p="${was}"]`)?.focus();
        return;
      }
      case "rec-one":
        S.recording[p.id] = "program";
        LP.panel = "";
        drawPlayer();
        lp.querySelector('[data-lv-p="record"]')?.focus();
        return say(`Recording ${p.title} to ${clock(p.at + p.len)}.`);
      case "rec-series": {
        const m = makeRule(p, "series");
        LP.panel = "";
        drawPlayer();
        lp.querySelector('[data-lv-p="record"]')?.focus();
        return say(
          m.existed
            ? `You already record ${p.title}: its rule records this one too.`
            : `Recording ${p.title}, now and every episode the guide shows.`,
        );
      }
      case "unrecord": {
        const back = () => {
          drawPlayer();
          lp.querySelector('[data-lv-p="record"]')?.focus();
        };
        LP.panel = "";
        back();
        return askStop(p, () => {
          delete S.recording[p.id];
          back();
          say(`Stopped recording ${p.title}. What it wrote is gone.`);
        });
      }
      case "take": {
        tookOver.add(c.id);
        LP.state = "";
        const from = chById(LP.smallHolds ? "field1" : "world").name;
        LP.smallHolds = false;
        LP.startHolds = false;
        drawPlayer();
        say(`Took over the connection from ${from}. Playing ${c.name}.`);
        lp.querySelector('[data-lv-p="toggle"]')?.focus();
        return;
      }
      case "retry":
        return drawPlayer();
      case "here":
        return;
      case "help":
        lp.querySelector(".p-help").hidden = false;
        lp.querySelector('[data-lv-p="help-close"]').focus();
        return;
      case "help-close":
        lp.querySelector(".p-help").hidden = true;
        lp.querySelector('[data-lv-p="help"]').focus();
        return;
      case "mute":
        LP.muted = !LP.muted;
        (t || lp.querySelector('[data-lv-p="mute"]'))?.setAttribute("aria-pressed", LP.muted);
        return say(LP.muted ? "Muted." : "Sound on.");
      case "full":
        return say("Full screen.");
      case "tracks":
        return say("Audio and subtitles: English, stereo. Subtitles off.");
    }
  }
  lp.addEventListener("click", (e) => {
    if (LP.mini && e.target.closest(".p-frame")) {
      act("expand");
      return;
    }
    const to = e.target.closest("[data-lv-cast-to]");
    if (to) {
      e.preventDefault();
      chooseWhere(to.dataset.lvCastTo);
      return;
    }
    const t = e.target.closest("[data-lv-p]");
    if (t && t.getAttribute("aria-disabled") !== "true") {
      e.preventDefault();
      act(t.dataset.lvP, t);
    }
  });
  document.addEventListener("keydown", (e) => {
    if (
      lp.hidden ||
      LP.mini ||
      dlg.open ||
      e.target.closest?.("dialog") ||
      e.target.closest?.("input,select,textarea") ||
      e.metaKey ||
      e.ctrlKey ||
      e.altKey
    )
      return;
    const k = e.key;
    if (k === "Escape") {
      if (!lp.querySelector(".p-help").hidden) return act("help-close");
      if (LP.panel) return act("panel-close");
      return act("leave");
    }
    const map = {
      " ": "toggle",
      k: "toggle",
      K: "toggle",
      j: "back10",
      J: "back10",
      l: "fwd10",
      L: "fwd10",
      e: "live",
      E: "live",
      g: "guide",
      G: "guide",
      r: "record",
      R: "record",
      m: "mute",
      M: "mute",
      ArrowLeft: "back10",
      ArrowRight: "fwd10",
      f: "full",
      F: "full",
      PageUp: "ch-up",
      PageDown: "ch-down",
      "?": "help",
      ChannelUp: "ch-up",
      ChannelDown: "ch-down",
    };
    if (k === " " && e.target.closest?.("button,a")) return;
    // The arrows seek in the buffer only from the bar or with nothing focused; on a button they move focus (tv.js).
    if ((k === "ArrowLeft" || k === "ArrowRight") && e.target.closest?.("button,a")) return;
    if (map[k] && LP.cast !== null && ["full", "tracks"].includes(map[k])) return;
    if (map[k] && !(LP.state && !["ch-up", "ch-down", "guide"].includes(map[k]))) {
      e.preventDefault();
      act(map[k]);
    }
  });

  /* ---------- Routing and events ---------- */

  let lastLive = "#live";
  function render(parts) {
    const [, sub = "", a = ""] = parts;
    view.classList.add("lv-page");
    // A rule opened from the player's Record opens over it; anything else leaves the player.
    if (sub !== "watch" && !(sub === "rule" && !lp.hidden && !LP.mini)) minimizePlayer();
    if (!limits().live) {
      view.innerHTML = notAllowed();
      return;
    }
    if (S.noProviders) {
      view.innerHTML = notSetUp();
      return;
    }
    // A channel outside the profile's groups isn't there for it, even by its address.
    const seen = (id) => {
      const c = chById(id);
      return !!c && visibleChannels().includes(c);
    };
    if ((sub === "watch" && !seen(a)) || (sub === "program" && progById(a) && !seen(progById(a).ch))) {
      location.replace("#live");
      return;
    }
    if (sub === "rule" && !limits().record) {
      location.replace("#live");
      return;
    }
    if (sub === "watch") {
      // The player covers the guide it came from.
      if (!view.querySelector(".lv-head")) {
        view.innerHTML = guidePage();
        mountGuide();
      }
      return openPlayer(parts);
    }
    if (sub.startsWith("day-")) S.day = Math.max(0, Math.min(6, Number(sub.slice(4)) || 0));
    else if (!sub) S.day = 0;
    if (sub === "channels") {
      lastLive = "#live/channels";
      view.innerHTML = channelsPage();
      return;
    }
    if (sub === "recordings") {
      if (!limits().record) {
        location.replace("#live");
        return;
      }
      lastLive = location.hash;
      view.innerHTML = recordingsPage(a, parts[3] === "state-library-removed" ? RULES.find(seesRule) : null);
      S.flash = "";
      return;
    }
    if (sub === "rule") {
      if (!view.querySelector(".lv-head")) {
        view.innerHTML = recordingsPage("rules", parts[3] === "state-library-removed" ? ruleById(a) : null);
        S.flash = "";
      }
      const [kind, pid] = a.startsWith("new-")
        ? ["program", a.slice(4)]
        : a.startsWith("series-")
          ? ["series", a.slice(7)]
          : [null, null];
      if (kind) {
        const p = progById(pid);
        if (!p) return;
        const wk = workOf(p);
        ruleDialog(
          {
            kind: wk?.kind === "film" ? "program" : kind,
            title: wk?.kind === "episode" ? wk.title : p.title,
            channel: kind === "series" ? "any" : p.ch,
            episodes: "all",
            before: 0,
            after: 2,
            keep: "all",
            priority: "normal",
            library: wk?.kind === "film" ? "Movies" : "TV Shows",
          },
          p,
        );
      } else {
        // Another profile's rule isn't a member's to open, change or stop.
        const r = ruleById(a);
        if (!r || !seesRule(r)) {
          location.replace("#live/recordings/rules");
          return;
        }
        ruleDialog(r, null, parts[3] === "state-library-removed");
      }
      if (!lp.hidden && LP.ch) dlg.dataset.back = `#live/watch/${LP.ch}`;
      openDialog();
      return;
    }
    if (sub === "program") {
      const p = progById(a);
      if (!view.querySelector("[data-lv-guide]")) {
        S.day = p?.day || 0;
        view.innerHTML = guidePage();
        mountGuide(a);
      }
      if (p) {
        programDialog(p);
        openDialog();
      }
      return;
    }
    lastLive = location.hash || "#live";
    view.innerHTML = guidePage();
    mountGuide(S.focusProgram);
    S.focusProgram = null;
  }
  const redraw = () => {
    const keep = document.activeElement?.closest?.("[data-lv-group],[data-lv-find]");
    route();
    if (keep?.dataset.lvGroup) view.querySelector(`[data-lv-group="${CSS.escape(keep.dataset.lvGroup)}"]`)?.focus();
  };
  document.addEventListener("click", (e) => {
    const t = e.target;
    const close = t.closest("[data-lv-close]");
    if (close && dlg.contains(close)) {
      e.preventDefault();
      return dlg.close();
    }
    const go = t.closest("[data-lv-go]");
    if (go && dlg.contains(go)) {
      dlg.close();
      return;
    }
    const runCell = t.closest("[data-lv-run]");
    if (runCell) {
      dlgReturn = runCell;
      return runMenu(
        runCell.dataset.lvRun.split(" "),
        runCell.closest(".lv-row").querySelector("[data-lv-watch]").dataset.lvWatch,
      );
    }
    if (t.closest("[data-lv-daymenu]")) {
      dlgReturn = t.closest("[data-lv-daymenu]");
      return dayMenu();
    }
    if (t.closest("[data-lv-groupmenu]")) {
      dlgReturn = t.closest("[data-lv-groupmenu]");
      return groupMenu();
    }
    if (t.closest("[data-lv-find-open]")) {
      S.finding = true;
      route();
      view.querySelector(".lv-tbar [data-lv-find]")?.focus();
      return;
    }
    if (t.closest("[data-lv-find-done]")) {
      S.finding = false;
      S.find = "";
      route();
      view.querySelector("[data-lv-find-open]")?.focus();
      return;
    }
    const prog = t.closest("[data-lv-program]");
    if (prog) {
      // From a menu (a run of short programs), the dialog becomes the program's, as Also airs does.
      const inDialog = dlg.contains(prog);
      e.preventDefault();
      const p = progById(prog.dataset.lvProgram);
      if (!p) return;
      dlg.classList.remove("lv-menu-dlg");
      if (inDialog) dlg.scrollTop = 0;
      else dlgReturn = prog;
      history.pushState(null, "", `#live/program/${p.id}`);
      shownHashFix();
      programDialog(p);
      openDialog();
      return;
    }
    const star = t.closest("[data-lv-star]");
    if (star) {
      const id = star.dataset.lvStar;
      S.favorites.has(id) ? S.favorites.delete(id) : S.favorites.add(id);
      const was = star.dataset.lvStar;
      redraw();
      view.querySelector(`[data-lv-star="${was}"]`)?.focus();
      return;
    }
    if (t.closest("[data-lv-picker]")) {
      pickerDialog();
      openDialog();
      return;
    }
    const pin = t.closest("[data-lv-pin]");
    if (pin) {
      if (pin.getAttribute("aria-disabled") === "true") return;
      const g = pin.dataset.lvPin;
      S.pinned = S.pinned.includes(g) ? S.pinned.filter((x) => x !== g) : [...S.pinned, g];
      return repick(g, pin.closest("details")?.dataset.lvRegion);
    }
    const grp = t.closest("[data-lv-group]");
    if (grp && dlg.contains(grp)) {
      S.group = grp.dataset.lvGroup;
      S.chShown = CH_PAGE;
      dlgReturn = null;
      dlg.close();
      route();
      const chip = view.querySelector(`.lv-groups [data-lv-group="${CSS.escape(S.group)}"]`);
      (chip?.offsetParent ? chip : view.querySelector(".lv-tbar-group"))?.focus({ preventScroll: true });
      chip?.scrollIntoView({ block: "nearest", inline: "nearest" });
      return;
    }
    if (grp) {
      S.group = grp.dataset.lvGroup;
      S.chShown = CH_PAGE;
      return redraw();
    }
    if (t.closest("[data-lv-more]")) {
      S.chShown += CH_PAGE;
      const n = S.chShown - CH_PAGE;
      view.innerHTML = channelsPage();
      view.querySelectorAll(".lv-card-main")[n]?.focus();
      return;
    }
    const day = t.closest("[data-lv-day]");
    if (day && day.getAttribute("aria-disabled") !== "true") {
      if (dlg.contains(day)) {
        dlgReturn = null;
        dlg.close();
      }
      location.hash = Number(day.dataset.lvDay) ? `#live/day-${day.dataset.lvDay}` : "#live";
      return;
    }
    if (t.closest("[data-lv-now]")) {
      guideAnchor = null;
      if (S.day) {
        location.hash = "#live";
        return;
      }
      const sc = view.querySelector(".lv-guide-scroll");
      sc?.scrollTo({
        left: Math.max(0, nowLeft()),
        behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth",
      });
      const now = view.querySelector(".lv-cell.is-now");
      if (now) {
        const previous = sc.querySelector('[tabindex="0"]');
        if (previous) previous.tabIndex = -1;
        now.tabIndex = 0;
        now.focus({ preventScroll: true });
      }
      return;
    }
    if (t.closest("[data-lv-clear]")) {
      S.find = "";
      return redraw();
    }
    const rec = t.closest("[data-lv-record]");
    if (rec) {
      const p = progById(rec.dataset.lvRecord);
      S.recording[p.id] = "program";
      programDialog(p);
      openDialog();
      dlg.querySelector(".lv-dlg-rec")?.setAttribute("role", "status");
      refreshUnder();
      return;
    }
    const recS = t.closest("[data-lv-record-series]");
    if (recS) {
      dlg.close();
      location.hash = `#live/rule/series-${recS.dataset.lvRecordSeries}`;
      return;
    }
    const un = t.closest("[data-lv-unrecord]");
    if (un) {
      const p = progById(un.dataset.lvUnrecord);
      const off = () => {
        delete S.recording[p.id];
        programDialog(p);
        openDialog();
        refreshUnder();
      };
      if (recNow(p)) askStop(p, off);
      else off();
      return;
    }
    const save = t.closest("[data-lv-save-rule]");
    if (save?.getAttribute("aria-disabled") === "true") return e.preventDefault();
    if (save) {
      e.preventDefault();
      const library = dlg.querySelector("#lv-lib");
      if (!library.value) return window.boshAdmin.fieldError(library, "Choose a library.");
      const pid = save.dataset.program;
      const kind = dlg.querySelector("[name=lv-kind]:checked")?.value;
      // Record series, or a movie at any airing, makes a rule: it joins the Rules tab and records every airing it matches.
      // One airing is a recording of its own, not a rule.
      let made = null;
      if (pid && !save.dataset.lvSaveRule && (kind === "series" || kind === "movie")) {
        const p = progById(pid),
          val = (n) => dlg.querySelector(n)?.value;
        if (p)
          made = makeRule(p, kind, {
            episodes: kind === "series" ? val("[name=lv-eps]:checked") || "all" : "all",
            channel: kind === "series" && val("[name=lv-ch]:checked") === "one" ? p.ch : "any",
            before: Number(val("#lv-before")) || 0,
            after: Number(val("#lv-after")) || 0,
            keep: val("[name=lv-keep]:checked") || "all",
            keepN: Number(val("#lv-keepn")) || 5,
            priority: val("[name=lv-pri]:checked") || "normal",
            library: val("#lv-lib") || "TV Shows",
          });
      } else if (pid) S.recording[pid] = "program";
      const r = ruleById(save.dataset.lvSaveRule);
      if (r) {
        r.priority = dlg.querySelector("[name=lv-pri]:checked").value;
        if (r.id === "r-lasso" && S.fixed !== "airing") S.fixed = r.priority === "high" ? "priority" : null;
      }
      const fromPlayer = !lp.hidden && dlg.dataset.back?.startsWith("#live/watch/") ? dlg.dataset.back : "";
      if (fromPlayer)
        say(made ? (made.existed ? "Saved the rule." : "Added the rule.") : r ? "Saved the rule." : "Recording added.");
      else
        S.flash = made
          ? `${made.existed ? "Saved" : "Added"} the “${esc(made.rule.title)}” rule.`
          : r
            ? `Saved the “${esc(r.title)}” rule.`
            : "Recording added.";
      dlg.close();
      location.hash = fromPlayer || (made ? "#live/recordings/rules" : "#live/recordings");
      return;
    }
    // Deleting what was recorded asks first: its file and its copy go.
    const delRec = t.closest("[data-lv-delete-rec]");
    if (delRec) {
      const i = RECORDED.findIndex((x) => x.id === delRec.dataset.lvDeleteRec);
      if (i < 0) return;
      const x = RECORDED[i];
      if (
        !confirm(
          `Delete the recording of ${x.title}? ${x.state === "recorded" ? "Its file and its copy in your library go." : "It comes off this list."} Its rule won’t record it again.`,
        )
      )
        return;
      RECORDED.splice(i, 1);
      S.flash = `Deleted the recording of ${esc(x.title)}.`;
      route();
      return;
    }
    const drop = t.closest("[data-lv-drop-rule]");
    // Stopping a rule asks first, in place: the button turns into the question.
    if (drop && !drop.dataset.sure) {
      drop.dataset.sure = "1";
      drop.textContent = "Yes, stop it: what it recorded stays";
      drop.focus();
      return;
    }
    if (drop) {
      const i = RULES.findIndex((r) => r.id === drop.dataset.lvDropRule);
      if (i < 0 || !seesRule(RULES[i])) return;
      const [r] = RULES.splice(i, 1);
      S.flash = `Stopped the “${esc(r.title)}” rule. What it recorded stays in your library.`;
      dlg.close();
      location.hash = "#live/recordings/rules";
      return;
    }
    const fix = t.closest("[data-lv-fix]");
    if (fix) {
      const displaced = seesRule(ruleById("r-desk")) ? "The Night Desk" : "Another recording";
      if (
        fix.dataset.lvFix === "priority" &&
        !confirm(`Raise Ted Lasso to high priority? Ted Lasso will record. ${displaced} will be missed.`)
      )
        return;
      S.fixed = fix.dataset.lvFix;
      if (S.fixed === "priority") {
        ruleById("r-lasso").priority = "high";
        ruleById("r-desk").priority = "normal";
      }
      S.flash =
        S.fixed === "airing"
          ? "Ted Lasso records on Friday at 11:05 PM instead. Thursday’s conflict is gone."
          : `Ted Lasso is high priority now. ${displaced} will be missed on Thursday.`;
      route();
      view.querySelector(".lv-notice.good")?.focus();
      return;
    }
  });
  // A change in the dialog redraws the guide under it, so its marks agree.
  function refreshUnder() {
    const sc = view.querySelector(".lv-guide-scroll");
    if (!sc || !view.querySelector("[data-lv-guide]")) return;
    const x = sc.scrollLeft,
      back = cellKey(dlgReturn);
    view.innerHTML = guidePage();
    mountGuide(undefined, x);
    // The dialog gives focus back to the same program (or run), now redrawn.
    if (back) dlgReturn = view.querySelector(back) || dlgReturn;
  }
  document.addEventListener("input", (e) => {
    const pq = e.target.closest("[data-lv-pickq]");
    if (pq) {
      S.pickQ = pq.value;
      dlg.querySelector("[data-lv-pick-body]").innerHTML = pickerBody();
      return;
    }
    const f = e.target.closest("[data-lv-find]");
    if (!f) return;
    S.find = f.value;
    const pos = f.selectionStart;
    const sc = view.querySelector(".lv-guide-scroll")?.scrollLeft;
    view.innerHTML = location.hash.startsWith("#live/channels") ? channelsPage() : guidePage();
    if (view.querySelector("[data-lv-guide]")) mountGuide(undefined, sc);
    // The same field again: the toolbar's on a phone, else the one above the guide.
    const nf = view.querySelector(f.closest(".lv-tbar") ? ".lv-tbar [data-lv-find]" : "[data-lv-find]");
    nf.focus();
    nf.setSelectionRange(pos, pos);
  });
  view.addEventListener("keydown", (e) => {
    const cell = e.target.closest?.(guideStops);
    // The guide moves its own focus, a remote's arrows too; at its edges tv.js takes over (to the toolbar and the rail).
    if (
      cell &&
      ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key) &&
      moveInGuide(cell, e.key)
    )
      e.preventDefault();
    // Numbers: "Channel 104", and it goes there when you stop typing, or at Enter.
    if (cell && /^[0-9.]$/.test(e.key) && !e.metaKey && !e.ctrlKey && !e.altKey) {
      e.preventDefault();
      clearTimeout(J.t);
      J.buf = (J.buf + e.key).slice(0, 6);
      jumpShow(`Channel <b>${esc(J.buf)}</b>`);
      J.t = setTimeout(jumpGo, 1300);
      return;
    }
    if (cell && J.buf && e.key === "Enter") {
      e.preventDefault();
      jumpGo();
      return;
    }
    if (cell && J.buf && e.key === "Escape") {
      clearTimeout(J.t);
      J.buf = "";
      jumpShow("");
    }
  });

  extraPages.live = {
    title: (parts) =>
      parts[1] === "watch"
        ? (chById(parts[2])?.name || "Live TV") + " · Live TV"
        : parts[1] === "channels"
          ? "Channels · Live TV"
          : parts[1] === "recordings"
            ? "Recordings · Live TV"
            : "Live TV",
    active: "live",
    render,
  };
  // Anywhere else the channel keeps playing small; a film or an episode starting stops it (one thing plays at a time).
  renderHooks.push((parts) => {
    if (parts[0] !== "live") view.classList.remove("lv-page");
    if (parts[0] === "play") closePlayer(null);
    else if (parts[0] !== "live") minimizePlayer();
  });
  paintDestinations();

  /* ---------- On a work's page: a recording is a copy like any other ---------- */

  // Silo S2 E7 recorded tonight, E8 at 9; Stick S2 E5 tomorrow. index.html's episode rows ask.
  window.liveEpisodeNote = (show, season, number) => {
    const key = `${show.id}/${season}/${number}`;
    if (key === "show-silo/2/7")
      return { now: true, text: "Recording now on 402 Drama Box, until 9:05 PM", href: "#live/recordings" };
    if (key === "show-silo/2/8")
      return { text: "Records tonight at 9:00 PM on 402 Drama Box", href: "#live/recordings" };
    if (key === "show-stick/2/5") return { text: "Records tomorrow at 9:00 PM on 401 Pilot", href: "#live/recordings" };
    if (key === "show-silo/2/6")
      return {
        recorded: "Recorded from 402 Drama Box on November 17",
        path: "/volume1/media/TV/Silo/Season 02/Silo - S02E06 - Barricades (recorded 2026-11-17).ts",
      };
    return null;
  };
  // Home Alone recorded from 303 Family last Friday: a second copy, beside the file that was here.
  if (typeof serverSample !== "undefined" && !serverSample.copies["film-344796733"]) {
    const files = {
      container: "MPEG-TS",
      hdr: "None (SDR)",
      subtitles: ["English · Closed captions (CEA-608)"],
      runtime: "1h 43m",
    };
    serverSample.copies["film-344796733"] = [
      {
        id: "ha-file",
        edition: "Theatrical",
        resolution: "1080p",
        hdr: "SDR",
        audio: "Dolby Digital 5.1",
        size: "7.9 GB",
        location: "loc-kids",
        file: {
          ...files,
          path: "/volume1/media/Kids/Home Alone (1990)/Home.Alone.1990.1080p.BluRay.mkv",
          container: "Matroska",
          video: "H.264 High · 1920×1080 · 23.976 fps · 9.8 Mbps",
          audio: ["English · AC-3 5.1 (default)"],
          subtitles: ["English · SubRip"],
          probed: "2026-11-02T03:00",
        },
      },
      {
        id: "ha-rec",
        edition: "Recorded from 303 Family",
        resolution: "720p",
        hdr: "SDR",
        audio: "AAC 2.0",
        size: "3.4 GB",
        location: "loc-kids",
        file: {
          ...files,
          path: "/volume1/media/Kids/Home Alone (1990)/Home Alone (1990) - recorded 2026-11-20.ts",
          video: "H.264 High · 1280×720 · 59.94 fps · 4.2 Mbps",
          audio: ["English · AAC 2.0 (default)", "Spanish · AAC 2.0"],
          probed: "2026-11-21T01:52",
        },
      },
    ];
  }
  // Thursday's Ted Lasso (S4 E3) isn't in the library, so Priya's series rule wants it.
  {
    const e = (typeof shows !== "undefined" ? shows : [])
      .find((s) => s.id === "show-ted-lasso")
      ?.seasons.find((s) => s.number === 4)
      ?.episodes.find((x) => x[0] === 3);
    if (e) e[6] = { ...(e[6] || {}), missing: true };
  }
  window.boshLive = {
    BIG,
    groupTag,
    groupLabel,
    groupPlain,
    groupAlike,
    PROVIDERS,
    GROUPS,
    CH,
    chById,
    programs,
    onNow,
    recNow,
    ruleOf,
    mockProfile: () => mock.profile.id,
    logo,
    icon,
    filled,
    clock,
    NOW,
    S,
    RULES,
    limits,
    clearPrograms,
    recMark,
    nameOf,
  };

  /* ---------- The mockup's controls ---------- */

  const group = addMock(
    "Live TV (phase 3)",
    `
    <a href="#live">The guide, now</a>
    <a href="#live/day-2">Thursday, with the conflict</a>
    <a href="#live/program/seven-0-">A program matched to a work</a>
    <a href="#live/program/classics-0-">A program matched to nothing</a>
    <a href="#live/channels">Channels: what’s on now</a>
    <a href="#live/recordings">Recordings coming up, with a conflict</a>
    <a href="#live/recordings/recorded">What was recorded</a>
    <a href="#live/recordings/rules">Recording rules</a>
    <a href="#live/recordings/rules/state-library-removed">Recording rules: one whose library was removed</a>
    <a href="#live/rule/r-silo">A series rule</a>
    <a href="#live/rule/r-silo/state-library-removed">A rule whose library was removed</a>
    <hr>
    <a href="#live/watch/seven">Watching Seven, live</a>
    <a href="#live/watch/seven/state-behind">Behind live</a>
    <a href="#live/watch/seven/state-paused">Paused</a>
    <a href="#live/watch/seven/state-guide">The guide over the picture</a>
    <a href="#live/watch/seven/state-record">Record</a>
    <a href="#live/watch/drama">Drama Box, recording now</a>
    <a href="#live/watch/seven/state-switching">A feed failing over</a>
    <a href="#live/watch/seven/state-failover">Switched to another feed</a>
    <a href="#live/watch/classics">No connection free</a>
    <a href="#live/watch/classics/state-no-connection-small">No connection free: one is a small player’s</a>
    <a href="#live/watch/classics/state-no-connection-starting">No connection free: one is a channel still starting</a>
    <a href="#live/watch/classics/state-no-connection-unseen">No connection free: one is a channel the profile can’t see (as a member)</a>
    <a href="#live/watch/field1/state-taken-over">Taken over</a>
    <a href="#live/watch/racing">A channel offline</a>
    <a href="#live/watch/seven" data-lv-mock-mini="0">The small player, live</a>
    <a href="#live/watch/seven/state-behind" data-lv-mock-mini="84">The small player, behind live</a>
    <a href="#live/watch/field1" data-lv-mock-mini="0" data-lv-mock-waits="taken-over">The small player, a card waiting over changes not saved</a>
    <hr>
    <p class="mock-note">Casting a channel: Kitchen TV is Google Cast, the Living Room Apple TV AirPlay.</p>
    <a href="#live" data-lv-mock-goes="1">The guide, with Play going to Kitchen TV</a>
    <a href="#live/program/seven-0-" data-lv-mock-goes="1">Watch on Kitchen TV, in a program’s detail</a>
    <a href="#live/watch/seven/state-not-sent">Watch with Play going to a Bosh player: it plays here, and says why</a>
    <a href="#live/watch/seven/state-cast-panel">The player’s Watch on panel</a>
    <a href="#live/watch/seven/state-cast-panel-behind">The Watch on panel, 1:24 behind live</a>
    <a href="#live/watch/seven/on-1">The player as Kitchen TV’s remote</a>
    <a href="#live/watch/seven/on-0">The remote for an Apple TV (no volume)</a>
    <a href="#live/watch/public/on-1/state-cast-changing">Channel up: starting 13.1 Public 13</a>
    <a href="#live/watch/racing/on-1">Channel up to one that’s off air</a>
    <a href="#live/watch/racing/on-1/state-cast-made-way">The same, its provider’s one connection let go for it</a>
    <a href="#live/watch/seven/on-1/state-cast-stop-failed">Stop or Watch here that didn’t stop Kitchen TV</a>
    <a href="#live/watch/seven/on-1" data-lv-mock-menu>The cast menu with a channel in Now playing</a>
    <a href="#live/watch/seven/on-1" data-lv-mock-mini="0">The small player as the remote</a>
    <a href="#live/watch/seven/on-1" data-lv-mock-mini="0" data-lv-mock-waits="cast-taken-over">The small remote, a card waiting over changes not saved</a>
    <a href="#live/watch/seven/on-1/state-cast-stop-failed" data-lv-mock-mini="0">The small remote, saying what it was refused over changes not saved</a>
    <a href="#live/watch/seven/on-1" data-lv-mock-castguide>The guide while Seven plays on Kitchen TV</a>
    <a href="#live/watch/classics/on-1">No connection free for Kitchen TV</a>
    <a href="#live/watch/field1/on-1/state-cast-taken-over">Stopped: taken over</a>
    <a href="#live/watch/world/on-1/state-cast-taken-back">Stopped: taken back</a>
    <a href="#live/watch/racing/on-1/state-cast-offline">Stopped: the channel went off air</a>
    <a href="#live/watch/seven/on-1/state-cast-lost">Stopped: Kitchen TV lost</a>
    <a href="#live/watch/seven/on-1/state-cast-change-failed">Stopped: a change of channel that didn’t start</a>
    <hr>
    <fieldset class="mock-radios"><legend>A large lineup (Globe IPTV: 25,312 channels in 2,048 groups)</legend>
      <label><input type="radio" name="mock-live-big" value="off"> Off</label>
      <label><input type="radio" name="mock-live-big" value="chosen"> On, with the groups its import kept</label>
      <label><input type="radio" name="mock-live-big" value="all"> On, with every group shown</label></fieldset>
    <button type="button" data-lv-mock-fresh>A first look: no favorites, nothing watched or pinned</button>
    <button type="button" data-lv-mock-pins>With 3 pinned groups</button>
    <label><input type="checkbox" id="mock-live-none"> No providers yet</label>
    <label><input type="checkbox" id="mock-live-out"> Schedules Direct lapsed (the guide runs out)</label>
    <p class="mock-note">Kids sees only the Kids group and doesn’t record; Theo doesn’t watch Live TV.</p>
    <button type="button" data-live-as="kids">See it as Kids</button>
    <button type="button" data-live-as="robin">See it as Robin (a member)</button>
    <button type="button" data-live-as="simon">See it as Simon</button>`,
  );
  // Program links by their channel and day: the first on now.
  group.querySelectorAll('a[href^="#live/program/"]').forEach((a) => {
    const c = chById(a.getAttribute("href").split("/")[2].split("-")[0]);
    const p = onNow(c);
    if (p) a.href = `#live/program/${p.id}`;
  });
  // The small player: open the channel, then leave it for the guide.
  // The casting links start from no take-over; the browser's own states play here, not where an earlier link sent Play.
  group.addEventListener(
    "click",
    (e) => {
      const a = e.target.closest('a[href^="#live/watch/"]');
      if (!a) return;
      tookOver.clear();
      if (!a.matches('[href*="/on-"], [href*="state-cast"]')) {
        selectedDevice = null;
        for (const [i, k] of [...casts]) if (k.live) casts.delete(i);
        updateDevices();
      }
    },
    true,
  );
  // Play goes to Kitchen TV, as if chosen in the cast menu.
  group.querySelectorAll("[data-lv-mock-goes]").forEach((a) =>
    a.addEventListener(
      "click",
      () => {
        selectedDevice = Number(a.dataset.lvMockGoes);
        updateDevices();
      },
      true,
    ),
  );
  // Start the cast, leave the remote, then open the cast menu or stay on the guide.
  group.querySelectorAll("[data-lv-mock-menu], [data-lv-mock-castguide]").forEach((a) =>
    a.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      location.hash = a.getAttribute("href");
      setTimeout(() => {
        closePlayer(null);
        location.hash = "#live";
        if (a.hasAttribute("data-lv-mock-menu"))
          setTimeout(() => {
            deviceAnchor = document.querySelector(".device-trigger");
            devicePicker.showPopover();
            devicePicker.querySelector("[data-lv-cast-ch]")?.focus();
          }, 120);
      }, 80);
    }),
  );
  group.querySelectorAll("[data-lv-mock-mini]").forEach((a) =>
    a.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      location.hash = a.getAttribute("href");
      setTimeout(() => {
        location.hash = "#live";
        const { lvMockWaits } = a.dataset;
        if (!lvMockWaits) return;
        setTimeout(() => {
          LP.state = lvMockWaits;
          drawPlayer();
          const on = LP.cast == null ? "" : ` on ${devName(LP.cast)}`;
          say(`${chById(LP.ch).name} isn’t playing${on}. Open the ${on ? "remote" : "player"} to see why.`);
        }, 60);
      }, 60);
    }),
  );
  group.querySelector("[data-lv-mock-fresh]").onclick = () => {
    if (S.big === "off") S.big = "chosen";
    S.favorites.clear();
    S.recent = [];
    S.pinned = [];
    S.group = "start";
    group.querySelector(`[name=mock-live-big][value=${S.big}]`).checked = true;
    location.hash === "#live" ? route() : (location.hash = "#live");
  };
  group.querySelector("[data-lv-mock-pins]").onclick = () => {
    if (S.big === "off") S.big = "chosen";
    S.pinned = ["US| Sport: Football", "UK| News", "US| Local: Northeast"];
    S.group = "start";
    group.querySelector(`[name=mock-live-big][value=${S.big}]`).checked = true;
    location.hash === "#live" ? route() : (location.hash = "#live");
  };
  group.querySelectorAll("[name=mock-live-big]").forEach((r) => {
    r.checked = r.value === S.big;
    r.onchange = () => {
      S.big = r.value;
      S.group = S.big === "off" ? "all" : "start";
      clearPrograms();
      paintDestinations();
      route();
    };
  });
  group.querySelector("#mock-live-none").onchange = (e) => {
    S.noProviders = e.target.checked;
    paintDestinations();
    route();
  };
  group.querySelector("#mock-live-out").onchange = (e) => {
    S.guideOut = e.target.checked;
    clearPrograms();
    route();
  };
  group.addEventListener("click", (e) => {
    const as = e.target.closest("[data-live-as]");
    if (!as) return;
    try {
      sessionStorage.setItem("bosh-profile", as.dataset.liveAs);
    } catch {}
    location.hash = "#live";
    location.reload();
  });
})();
