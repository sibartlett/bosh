// Settings → Live TV (phase 3, designed ahead of it): providers with their
// health, connections, reserve and order; guides, Schedules Direct's
// sign-in, lineups and station matching, and the days kept; the lineup
// editor (channels and their feeds: merge, split, keep apart, edit, feeds
// without a guide); and groups (rename, merge, hide, reorder, A to Z).
// Loaded after admin.js and live.js; uses window.boshAdmin and window.boshLive.
//
// Routes: #settings/live-tv[/providers]           providers
//         #settings/live-tv/providers/new[/<kind>] adding one
//         #settings/live-tv/guides                 guides
//         #settings/live-tv/guides/sd[/lineups|/match]  Schedules Direct
//         #settings/live-tv/channels               the lineup
//         #settings/live-tv/groups                 groups
(() => {
  const A = window.boshAdmin,
    L = window.boshLive;
  if (!A || !L) return;
  const { svg } = A,
    esc = escapeText,
    view = document.querySelector("main");
  Object.assign(A.P, {
    antenna: "M12 21V11 M8.5 7.5a5 5 0 0 1 7 0 M5.6 4.6a9 9 0 0 1 12.8 0 M12 11h.01 M8 21h8",
    iptv: "M3 6h18v12H3z M7 21h10 M12 18v3 M8 10l3 2-3 2z",
    playlist: "M4 6h12 M4 11h12 M4 16h7 M15 14.5v6l5-3z",
    merge: "M6 4v5a5 5 0 0 0 5 5h7 M15 11l3 3-3 3 M6 20v-4",
    split: "M6 4v16 M6 12h6a6 6 0 0 0 6-6V4 M15 7l3-3 3 3",
    apart: "M7 7l10 10 M17 7 7 17 M4 12h3 M17 12h3",
    guide: "M3.5 5h17v14h-17z M3.5 9.5h17 M9 9.5V19",
    eye: "M2.5 12s3.5-6.5 9.5-6.5 9.5 6.5 9.5 6.5-3.5 6.5-9.5 6.5S2.5 12 2.5 12z M12 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z",
    eyeOff:
      "M3 3l18 18 M10.6 5.6A10 10 0 0 1 12 5.5c6 0 9.5 6.5 9.5 6.5a17 17 0 0 1-3 3.8 M6.3 6.8C3.8 8.6 2.5 12 2.5 12s3.5 6.5 9.5 6.5a9 9 0 0 0 4.2-1",
    sort: "M4 7h9 M4 12h6 M4 17h3 M17 5v14 M14 16l3 3 3-3",
    key: "M14.5 4a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11z M10.5 13.5 4 20 M7 17l2 2",
  });

  /* ---------- Sample state ---------- */

  const T = {
    tab: "providers",
    providers: L.PROVIDERS.map((p) => ({ ...p })),
    health: { iptv: "ok", hdhr: "ok", m3u: "trouble" },
    testing: {},
    tested: {},
    buffer: 5,
    folder: "/volume1/media/Recordings",
    days: 7,
    filter: { provider: "all", region: "all", group: "all", state: "all", find: "" },
    open: { seven: true },
    selected: new Set(),
    sortAZ: { iptv: false, hdhr: false, m3u: true },
    hiddenGroups: new Set(["Shopping", "Pay-per-view", "Adult"]),
    groupOrder: null, // the administrators' own, once they drag
    sdLapsed: false,
    rulesWait: false, // recording rules a move from Plex left waiting for Live TV
    flash: "",
    jellyfin: "all", // channels in Jellyfin apps: 'all' a profile may watch, or 'favorites' (its Favorites and pinned groups)
    add: { kind: "xtream", tested: "", found: false },
    sd: { lineups: ["ant-94110"], matched: {} },
    // At scale: channels hidden or shown one by one, the page, everything matching chosen, the chooser and the groups list.
    bigHidden: new Map(),
    page: 1,
    selAll: null,
    choose: null,
    gUI: { find: "", state: "all", open: new Set(["US"]) },
  };
  const prov = (id) => T.providers.find((p) => p.id === id);
  const kindName = { xtream: "Xtream", m3u: "M3U playlist", hdhomerun: "HDHomeRun", server: "A paired server" };
  const kindIcon = { xtream: "iptv", m3u: "playlist", hdhomerun: "antenna" };
  // Connections in use now (8:42 PM, as Activity has them): Robin on World 24, Silo recording on Drama Box (Northwind IPTV); Harbor Patrol recording from the antenna.
  const USED = {
    iptv: [
      ["World 24", "Robin, on Bedroom TV"],
      ["Drama Box", "Recording Silo"],
    ],
    hdhr: [["KBSH", "Recording Harbor Patrol"]],
    m3u: [],
  };

  // The lineup as administrators see it: every channel, hidden ones and feeds without a guide too.
  const FEED_NAMES = {
    iptv: (c, q) => `US| ${c.name.toUpperCase()} ${q}`,
    hdhr: (c) => `${c.num} ${c.name}`,
    m3u: (c, q) => `${c.name} ${q}`,
    globe: (c, q) => `${chRegion(c) ? chRegion(c) + "| " : ""}${c.name.replace(/^[A-Z]{2}: /, "").toUpperCase()} ${q}`,
  };
  const extra = [
    {
      id: "seven1",
      num: "7.2",
      name: "Seven +1",
      group: "Local",
      mono: "7+",
      tone: 3,
      feeds: [{ prov: "iptv", q: "HD" }],
      guide: "xmltv",
      apart: ["seven"],
    },
    {
      id: "events",
      num: "290",
      name: "Pop-up Events 1",
      group: "Sport",
      mono: "E1",
      tone: 2,
      feeds: [{ prov: "iptv", q: "HD" }],
      guide: null,
    },
    {
      id: "ppv3",
      num: "291",
      name: "PPV 3",
      group: "Pay-per-view",
      mono: "P3",
      tone: 4,
      feeds: [{ prov: "iptv", q: "FHD" }],
      guide: null,
      hidden: true,
    },
    {
      id: "shop",
      num: "801",
      name: "Shop One",
      group: "Shopping",
      mono: "S1",
      tone: 1,
      feeds: [{ prov: "m3u", q: "SD" }],
      guide: "xmltv",
      hidden: true,
    },
  ];
  // A removed provider's feeds leave their channels, and a channel left with none leaves the lineup.
  const kept = (c) => ({ ...c, feeds: c.feeds.filter((f) => prov(f.prov)) });
  const lineup = () => {
    const own = [
      ...L.CH.filter((c) => !c.big).map((c) => ({ ...c, apart: c.id === "seven" ? ["seven1"] : [] })),
      ...extra,
    ]
      .map(kept)
      .filter((c) => c.feeds.length);
    return big() && prov("globe") ? own.concat(B.all()) : own;
  };
  const feedState = (c, f) =>
    c.offline
      ? "offline"
      : f.prov === "m3u" && T.health.m3u === "trouble"
        ? "offline"
        : (c.id === "field1" && f.q === "FHD") || (c.id === "drama" && f.prov === "iptv") || c.id === "kbsh"
          ? "in use"
          : "online";
  const guideName = (c) =>
    c.guide === "sd"
      ? `${c.name} (Schedules Direct)`
      : c.guide === "xmltv"
        ? `${c.name.toLowerCase().replace(/\W/g, "")}.us (XMLTV)`
        : c.guide === "iptv"
          ? `${c.name} (${c.big ? "Globe IPTV" : "Northwind IPTV"})`
          : "";
  const ALL_GROUPS = [...L.GROUPS, "Pay-per-view", "Shopping", "Adult"];
  // Where each group came from: [provider, the name it sent].
  const GROUP_FROM = {
    Local: [
      ["hdhr", "Antenna"],
      ["iptv", "US| Local"],
    ],
    News: [["iptv", "US| News"]],
    Sport: [
      ["iptv", "US| Sports"],
      ["m3u", "Sports HD"],
    ],
    Movies: [
      ["iptv", "US| Movies"],
      ["m3u", "Movies"],
    ],
    Entertainment: [["iptv", "US| Entertainment"]],
    Kids: [["iptv", "US| Kids"]],
    Documentaries: [["iptv", "US| Documentary"]],
    Music: [["m3u", "Music"]],
    "Pay-per-view": [["iptv", "US| PPV"]],
    Shopping: [["m3u", "Shopping"]],
    Adult: [["iptv", "XXX| Adult"]],
  };

  /* ---------- A large lineup: Globe IPTV (window.boshLive.BIG) ---------- */

  // A lineup over 2,000 channels or 100 groups is large: its import asks what
  // to bring in, defaulting to this server's country, and the groups it leaves
  // out (and new ones the provider adds later) arrive hidden, kept for later.
  const B = L.BIG;
  const big = () => L.S.big !== "off";
  const num = (x) => x.toLocaleString("en-US");
  const many = (k, one, more = one + "s") => `${num(k)} ${k === 1 ? one : more}`;
  const LARGE = { channels: 2000, groups: 100 };
  const COUNTRY = "US";
  const byRegion = new Map();
  for (const g of B.groups) {
    if (!byRegion.has(g.region)) byRegion.set(g.region, []);
    byRegion.get(g.region).push(g);
  }
  // Regions in the provider's order (this server's country first), then the groups with no prefix.
  const REGION_LIST = [...B.REGIONS, { code: "", name: "No region" }];
  const rKey = (code) => code || "-",
    rCode = (key) => (key === "-" ? "" : key);
  const rName = (code) => (code ? B.regionOf(code).name : "No region");
  const sumCh = (gs) => gs.reduce((a, g) => a + g.count, 0);
  // 'all' means the import kept everything; a change makes the choice a list.
  const explicit = () => {
    if (L.S.big === "all") {
      B.groups.forEach((g) => B.shown.add(g.name));
      L.S.big = "chosen";
      const rb = document.querySelector("[name=mock-live-big][value=chosen]");
      if (rb) rb.checked = true;
    }
  };
  const gShown = (name) => L.S.big === "all" || B.shown.has(name);
  // A channel hidden on its own, or by its group.
  // A channel hidden or shown by hand, else its group's state (or, in a small lineup, its own).
  const hid = (c) => (T.bigHidden.has(c.id) ? T.bigHidden.get(c.id) : c.big ? !gShown(c.group) : !!c.hidden);
  const chRegion = (c) => (c.big ? B.byName.get(c.group)?.region || "" : "");
  const startDefault = (g) => g.region === COUNTRY && !["Adult", "Shopping", "Radio"].includes(g.kind);
  // A region's checkbox is mixed when some of its groups are chosen: set after each draw.
  const setMixed = () =>
    view.querySelectorAll("input[data-mixed]").forEach((i) => {
      i.indeterminate = true;
    });
  const syncBig = () => {
    const has = T.providers.some((p) => p.id === "globe");
    if (big() && !has) {
      T.providers.push({ ...B.provider });
      T.health.globe = "ok";
    }
    if (!big() && has) T.providers = T.providers.filter((p) => p.id !== "globe");
  };

  /* ---------- The area ---------- */

  function tabs(cur) {
    const list = [
      ["providers", "Providers", T.health.m3u === "trouble" ? 1 : 0],
      ["guides", "Guides", T.sdLapsed ? 1 : 0],
      ["channels", "Channels"],
      ["groups", "Groups"],
    ];
    return `<nav class="section-links lib-tabs lva-tabs" aria-label="Live TV sections">${list.map(([id, label, n]) => `<a href="#settings/live-tv/${id}"${id === cur ? ' aria-current="page"' : ""}>${label}${n ? `<span class="tab-count">${num(n)} ${n === 1 ? "needs" : "need"} attention</span>` : ""}</a>`).join("")}</nav>`;
  }
  const flash = () =>
    T.flash ? `<p class="notice done flash" role="status">${svg("check")}<span>${T.flash}</span></p>` : "";
  const meter = (used, limit, label) =>
    `<span class="lva-meter" role="meter" aria-label="${esc(label)}" aria-valuemin="0" aria-valuemax="${limit}" aria-valuenow="${used}" aria-valuetext="${used} of ${limit} in use">${Array.from({ length: limit }, (_, i) => `<i class="${i < used ? "on" : ""}"></i>`).join("")}</span>`;
  const stepper = (id, label, value, min, max, hint) =>
    `<div class="field num"><label for="${id}">${label}</label><div class="stepper"><button type="button" data-lva-step="${id}" data-by="-1" aria-label="Less: ${esc(label)}"${value <= min ? ' aria-disabled="true"' : ""}>${svg("minus")}</button><input id="${id}" type="number" inputmode="numeric" min="${min}" max="${max}" value="${value}"${hint ? ` aria-describedby="${id}-hint"` : ""}><button type="button" data-lva-step="${id}" data-by="1" aria-label="More: ${esc(label)}"${value >= max ? ' aria-disabled="true"' : ""}>${svg("plus")}</button></div>${hint ? `<p class="hint" id="${id}-hint">${hint}</p>` : ""}</div>`;

  /* Providers */

  function providerCard(p, i) {
    const used = USED[p.id] || [],
      h = T.health[p.id],
      testing = T.testing[p.id],
      tested = T.tested[p.id];
    const line = {
      iptv: "Xtream · 1,284 feeds in 41 groups",
      hdhr: "HDHomeRun FLEX 4K at 192.168.1.40 · 38 channels from the antenna",
      m3u: "M3U playlist · 212 feeds in 9 groups",
      globe: "Xtream · 25,312 feeds in 2,048 groups from 80 regions",
    }[p.id];
    // A large lineup says how much of it is shown, and where to choose.
    const shownG = p.big ? B.groups.filter((g) => gShown(g.name)) : null;
    const shownCh = p.big ? B.all().filter((c) => !hid(c)).length : 0;
    return `<li class="lib-card lva-prov" data-prov="${p.id}">
      <div class="lib-head">
        <span class="grip" aria-hidden="true" title="Drag to reorder">${svg("grip")}</span>
        <span class="lib-kind">${svg(kindIcon[p.kind])}</span>
        <div class="lib-title"><h2>${esc(p.name)}</h2><p>${line}</p></div>
        <span class="pill ${h === "ok" ? "ok" : ""}">${h === "ok" ? "Working" : `${svg("offline")}Can’t reach it`}</span>
        <div class="lib-order" role="group" aria-label="Order">
          <button type="button" class="icon-btn" data-lva-move="${p.id}" data-by="-1" aria-label="Move ${esc(p.name)} up"${i === 0 ? ' aria-disabled="true"' : ""}>${svg("up")}</button>
          <button type="button" class="icon-btn" data-lva-move="${p.id}" data-by="1" aria-label="Move ${esc(p.name)} down"${i === T.providers.length - 1 ? ' aria-disabled="true"' : ""}>${svg("down")}</button>
        </div>
        <div class="lib-actions">
          <button type="button" class="btn secondary" data-lva-test="${p.id}"${testing ? ' aria-disabled="true"' : ""}>${testing ? svg("busy", "spin") : svg("check")}${testing ? "Testing…" : "Test"}</button>
          <button type="button" class="btn quiet" data-lva-edit="${p.id}" aria-label="Edit ${esc(p.name)}">${svg("pencil")}Edit</button>
        </div>
      </div>
      ${tested ? `<p class="notice ${tested.ok ? "done" : "problem"} lva-tested" role="status">${svg(tested.ok ? "check" : "alert")}<span>${tested.text}</span></p>` : ""}
      ${h === "trouble" ? `<div class="notice trouble lva-trouble">${svg("offline")}<p><strong>Bosh couldn’t reach this playlist at 5:00 AM.</strong> Its address answered 503, busy. Its 212 feeds stay as they were, shown offline, and Bosh tries again at 11:00 AM.</p></div>` : ""}
      <dl class="facts lva-facts">
        <div><dt>Connections</dt><dd><span class="lva-conn">${meter(used.length, p.limit, p.name + " connections")}<span><strong>${used.length} of ${p.limit} in use</strong>${used.length ? `<small>${used.map(([ch, who]) => `${esc(ch)}: ${esc(who)}`).join(" · ")}</small>` : ""}</span></span></dd></div>
        <div><dt>Limit</dt><dd>${p.limitKnown ? `${p.limit}, ${p.kind === "hdhomerun" ? "the tuner’s count" : "from the account"}` : `${p.limit}, set here <button type="button" class="link-btn" data-lva-edit="${p.id}">Change</button>`}</dd></div>
        <div><dt>Kept for this home</dt><dd>${p.reserve ? `${p.reserve} <span class="adm-muted">· paired servers never use ${p.reserve === 1 ? "it" : "them"}</span>` : "None"}</dd></div>
        ${
          p.big
            ? `<div><dt>Shown</dt><dd>${num(shownCh)} channels, in ${num(shownG.length)} of ${num(B.groups.length)} groups <a href="#settings/live-tv/providers/globe/choose">Choose groups</a></dd></div>
        <div><dt>New groups</dt><dd>Wait for you in Groups <span class="adm-muted">· it’s a large lineup</span></dd></div>`
            : ""
        }
        ${p.kind === "xtream" ? `<div><dt>Subscription</dt><dd>Active until ${p.big ? "June 1, 2027" : "March 3, 2027"}</dd></div>` : ""}
        <div><dt>Refreshed</dt><dd>${p.id === "m3u" ? "Yesterday at 5:00 AM" : "Today at 4:00 AM"} <span class="adm-muted">· channels daily, at 4:00 AM</span></dd></div>
      </dl>
    </li>`;
  }
  function providersPage() {
    return `${A.areaHead("live-tv", { extra: `<a class="btn primary" href="#settings/live-tv/providers/new">${svg("plus")}Add a provider</a>` })}
      ${tabs("providers")}${flash()}
      ${T.rulesWait ? `<div class="notice done lva-rules">${svg("mvRec")}<div><p><strong>Live TV has channels now: 3 recording rules can come over</strong></p><p>Move in again to bring them. Nothing comes twice.</p><a class="btn secondary" href="#settings/moving-in/again">${svg("mvMove")}Move in again</a></div></div>` : ""}
      <p class="order-line" id="lva-order-help">When a channel comes from several providers, Bosh picks a feed in this order, after the ones with a connection free. Drag a provider by its handle, or use its arrows.</p>
      <ol class="lib-list" aria-describedby="lva-order-help">${T.providers.map(providerCard).join("")}</ol>
      <section class="pb-section lva-sec" aria-labelledby="lva-watch-h">
        <div class="pb-head"><h2 id="lva-watch-h">Watching and recording</h2><span class="saved-note" id="lva-saved-watch" hidden>${svg("check")}Saved</span></div>
        <div class="row lva-row">${stepper("lva-buffer", "Pause buffer, in minutes", T.buffer, 1, 60, "How far back people can pause and rewind a channel. Each running channel keeps this much on the scratch disk: about 225 MB for 5 minutes of HD.")}</div>
        <fieldset class="choice lva-jf" aria-describedby="lva-jf-hint"><legend>Channels in Jellyfin apps</legend>
          <label><input type="radio" name="lva-jf" value="all"${T.jellyfin === "all" ? " checked" : ""}><span>Every channel the profile may watch</span></label>
          <label><input type="radio" name="lva-jf" value="favorites"${T.jellyfin === "favorites" ? " checked" : ""}><span>Only its Favorites and pinned groups</span></label>
          <p class="hint" id="lva-jf-hint">Jellyfin’s apps have no groups to choose from, and many load the whole list into their guide.</p>
          ${big() ? `<div class="notice caution">${svg("alert")}<p>Some profiles may watch more than 1,000 channels. Favorites and pinned groups keeps Jellyfin’s apps quick.</p></div>` : ""}
        </fieldset>
        <form class="row" id="lva-folder-form" novalidate><div class="field grow"><label for="lva-folder">Recordings folder</label><input id="lva-folder" class="mono" value="${esc(T.folder)}" spellcheck="false" aria-describedby="lva-folder-hint"><p class="hint" id="lva-folder-hint">Where recordings are written. Each is then a copy in its show’s or movie’s library, as a file in this folder. 812 GB free.</p></div><button class="btn secondary">Save</button></form>
      </section>`;
  }

  /* Adding a provider */

  function addPage(kind, large) {
    const k = kind || T.add.kind;
    const ad = T.add;
    if (large && !ad.big) {
      ad.big = true;
      ad.tested = "";
    }
    if (!large && ad.big) {
      ad.big = false;
      ad.tested = "";
    }
    const kinds = [
      ["xtream", "Xtream", "An IPTV subscription with a server address, user name and password", "iptv"],
      ["m3u", "M3U playlist", "An IPTV playlist, by address or as a file", "playlist"],
      ["hdhomerun", "HDHomeRun", "A network tuner for antenna or cable, found on your network", "antenna"],
    ];
    const test = ad.testing
      ? `<p class="lva-testline" role="status">${svg("busy", "spin")}Testing… reading the ${k === "hdhomerun" ? "tuner’s lineup" : "channel list"}</p>`
      : ad.tested
        ? `<p class="notice done" role="status">${svg("check")}<span>${ad.tested}</span></p>`
        : "";
    const form =
      k === "xtream"
        ? `
        <div class="field"><label for="lva-a-name">Name</label><input id="lva-a-name" value="${ad.big ? "Globe IPTV" : "Northwind IPTV"}" autocomplete="off"><p class="hint">What Settings and Activity call it. People only ever see channels.</p></div>
        <div class="field"><label for="lva-a-url">Server address</label><input id="lva-a-url" class="mono" placeholder="http://line.example.tv:8080" spellcheck="false"></div>
        <div class="row lva-row"><div class="field"><label for="lva-a-user">User name</label><input id="lva-a-user" autocomplete="off" spellcheck="false"></div>
        <div class="field"><label for="lva-a-pass">Password</label><div class="control"><input id="lva-a-pass" type="password" class="has-toggle" autocomplete="off"><button type="button" class="reveal" aria-pressed="false" aria-controls="lva-a-pass">Show</button></div></div></div>
        <p class="hint">Kept as secrets: nobody sees them again, here or in a backup without its passphrase. The transcoder never sees them either.</p>`
        : k === "m3u"
          ? `
        <div class="field"><label for="lva-a-name">Name</label><input id="lva-a-name" value="Backup playlist" autocomplete="off"></div>
        <fieldset class="seg"><legend>The playlist</legend><div class="seg-track"><label><input type="radio" name="lva-a-src" value="url" checked><span>An address</span></label><label><input type="radio" name="lva-a-src" value="file"><span>A file</span></label></div></fieldset>
        <div class="field"><label for="lva-a-url">Playlist address</label><input id="lva-a-url" class="mono" placeholder="https://example.tv/get.php?username=…&amp;type=m3u_plus" spellcheck="false" aria-describedby="lva-a-url-hint"><p class="hint" id="lva-a-url-hint">An address often holds a user name and password, so Bosh keeps it as a secret.</p></div>
        <div class="row lva-row">${stepper("lva-a-limit", "Connections at once", 1, 1, 20, "M3U playlists don’t say: use what your subscription allows.")}</div>`
          : `
        <div class="lva-found" aria-live="polite">${
          ad.found
            ? `<fieldset class="choice"><legend>Found on your network</legend>
          <label class="is-off"><input type="radio" name="lva-a-tuner" disabled><span>HDHomeRun FLEX 4K<small>192.168.1.40 · 4 tuners · Antenna · Already added</small></span></label>
          <label><input type="radio" name="lva-a-tuner" checked><span>HDHomeRun CONNECT DUO<small>192.168.1.52 · 2 tuners · Cable</small></span></label></fieldset>`
            : `<p class="lva-testline">${svg("busy", "spin")}Looking on your network…</p>`
        }</div>
        <details class="lva-manual"><summary>Not listed? Enter its address</summary><div class="field"><label for="lva-a-ip">Tuner address</label><input id="lva-a-ip" class="mono" placeholder="192.168.1.52" spellcheck="false"><p class="hint">Tuners on another network, or behind a VPN, aren’t found on their own. Threadfin and other bridges that act as an HDHomeRun work here too.</p></div></details>`;
    const steps = ad.big
      ? `<ol class="lva-steps"><li class="now" aria-current="step"><span>1</span>Connect</li><li><span>2</span>Choose what to bring in</li></ol>`
      : "";
    return `${A.areaHead("live-tv", { title: "Add a provider", back: ["#settings/live-tv", "Live TV"] })}${steps}
      <p class="area-line">Its channels join the others: the same channel from two providers becomes one channel with two feeds. A lineup over ${num(LARGE.channels)} channels or ${LARGE.groups} groups is large: after the test you choose which regions and groups to bring in. Smaller ones come in whole.</p>
      <form class="lva-add" id="lva-add" novalidate>
        <fieldset class="lva-kinds"><legend>Kind</legend>${kinds.map(([v, t, d, ic]) => `<label class="lva-kind"><input type="radio" name="lva-kind" value="${v}"${v === k ? " checked" : ""}><span class="lva-kind-card">${svg(ic)}<strong>${t}</strong><small>${d}</small></span></label>`).join("")}</fieldset>
        <div class="lva-add-form">${form}</div>
        ${test}
        <div class="row-actions"><button type="button" class="btn secondary" data-lva-addtest>${svg("check")}Test</button><button class="btn primary">${ad.big && ad.tested ? "Next: choose what to bring in" : `Add ${k === "hdhomerun" ? "the tuner" : "the provider"}`}</button><a class="btn quiet" href="#settings/live-tv">Cancel</a></div>
      </form>`;
  }

  /* Choosing what a large lineup brings in */

  function choosePage(isNew) {
    const key = isNew ? "new" : "globe";
    if (T.choose?.key !== key)
      T.choose = {
        key,
        sel: new Set(B.groups.filter((g) => (isNew ? startDefault(g) : gShown(g.name))).map((g) => g.name)),
        open: new Set(),
        find: "",
      };
    const C = T.choose,
      find = C.find.trim().toLowerCase();
    const chosen = B.groups.filter((g) => C.sel.has(g.name)),
      chosenCh = sumCh(chosen),
      total = sumCh(B.groups);
    let listed = 0;
    const rows = REGION_LIST.map((r) => {
      const gs = byRegion.get(r.code) || [];
      const regionHit = !find || r.name.toLowerCase().includes(find) || r.code.toLowerCase() === find;
      const hits = regionHit ? gs : gs.filter((g) => g.name.toLowerCase().includes(find));
      if (!hits.length) return "";
      const on = gs.filter((g) => C.sel.has(g.name)),
        onCh = sumCh(on),
        allCh = sumCh(gs);
      const k = rKey(r.code),
        open = C.open.has(k) || (!!find && !regionHit);
      const show = open ? hits.slice(0, Math.max(0, 300 - listed)) : [];
      listed += show.length;
      return `<li class="lvc-region${on.length ? " is-on" : ""}">
        <div class="lvc-rhead">
          <input type="checkbox" class="lvc-box" id="lvc-r-${k}" data-lvc-region="${k}"${on.length === gs.length ? " checked" : ""}${on.length && on.length < gs.length ? " data-mixed" : ""} aria-label="Bring in all of ${esc(r.name)}">
          <button type="button" class="lvc-rtoggle" data-lvc-open="${k}" aria-expanded="${open}" aria-controls="lvc-g-${k}">
            <span class="lvc-code" aria-hidden="true">${r.code || "—"}</span>
            <span class="lvc-rname"><strong>${esc(r.name)}</strong><small>${on.length ? `${num(on.length)} of ${many(gs.length, "group")} · ${num(onCh)} of ${many(allCh, "channel")}` : `${many(gs.length, "group")} · ${many(allCh, "channel")}`}</small></span>
            ${svg("down", "chev")}</button>
        </div>
        <ul class="lvc-groups" id="lvc-g-${k}"${open ? "" : " hidden"}>${show.map((g) => `<li><label><input type="checkbox" data-lvc-group="${esc(g.name)}"${C.sel.has(g.name) ? " checked" : ""}><span class="mono">${esc(g.name)}</span><small>${many(g.count, "channel")}</small></label></li>`).join("")}${open && show.length < hits.length ? `<li class="lvc-more">${num(hits.length - show.length)} more. Narrow the search to see them.</li>` : ""}</ul>
      </li>`;
    }).join("");
    const back = isNew ? "#settings/live-tv/providers/new/xtream/large" : "#settings/live-tv";
    const steps = isNew
      ? `<ol class="lva-steps"><li class="done"><span>${svg("check")}</span>Connect</li><li class="now" aria-current="step"><span>2</span>Choose what to bring in</li></ol>`
      : "";
    return `${A.areaHead("live-tv", { title: isNew ? "Choose what to bring in" : "Choose Globe IPTV’s groups", back: isNew ? ["#settings/live-tv/providers/new/xtream/large", "Add a provider"] : ["#settings/live-tv", "Live TV"] })}${steps}
      <p class="area-line">Globe IPTV sends ${num(total)} channels in ${num(B.groups.length)} groups from ${B.REGIONS.length} regions. That’s a large lineup, so nothing is shown until you choose. Regions come from the start of each group’s name, like <span class="mono">UK| Sport</span>.</p>
      <div class="lvc-tools">
        <div class="field lvc-find"><label for="lvc-find">Find a region or group</label><input id="lvc-find" type="search" value="${esc(C.find)}" data-lvc-find autocomplete="off" placeholder="Germany, DE, Sport…"></div>
        <div class="lvc-quick" role="group" aria-label="Quick choices"><button type="button" class="btn secondary small" data-lvc-quick="country">${svg("home")}Only this server’s country (United States)</button><button type="button" class="btn quiet small" data-lvc-quick="clear">Clear</button></div>
      </div>
      ${rows ? `<ul class="lvc-regions" aria-label="Regions">${rows}</ul>` : `<div class="empty-state">${svg("search")}<h2>No region or group called “${esc(C.find)}”</h2><p>Try a country’s name, its two letters, or a kind of group, like Sport.</p></div>`}
      <div class="lvc-foot">
        <p class="lvc-sum" role="status">${chosen.length ? `<strong>${isNew ? "Bringing in" : "Showing"} ${num(chosenCh)} ${chosenCh === 1 ? "channel" : "channels"} in ${many(chosen.length, "group")}.</strong> <span>${num(total - chosenCh)} stay hidden: turn them on any time in Groups.</span>` : "<strong>Nothing chosen yet.</strong> <span>Choose at least one group.</span>"}</p>
        <div class="row-actions"><a class="btn quiet" href="${back}">${isNew ? "Back" : "Cancel"}</a><button type="button" class="btn primary" data-lvc-done="${key}"${chosen.length ? "" : ' aria-disabled="true"'}>${isNew ? `Bring in ${num(chosenCh)} channels` : `Show ${num(chosenCh)} channels`}</button></div>
      </div>`;
  }

  /* Guides */

  function guidesPage() {
    const g = [
      {
        id: "g-iptv",
        icon: "iptv",
        name: "Northwind IPTV’s own guide",
        line: "From the provider · 7 days",
        covers: "1,180 of 1,284 feeds",
        fetched: "Today at 4:10 AM",
        ok: true,
      },
      {
        id: "g-xmltv",
        icon: "file",
        name: "XMLTV: guide.example.net",
        line: "By address · kept as a secret · 14 days in the file",
        covers: "640 feeds, mostly from the backup playlist",
        fetched: "Today at 4:20 AM",
        ok: true,
      },
      {
        id: "g-hdhr",
        icon: "antenna",
        name: "HDHomeRun’s own guide",
        line: "From the tuner · the next 4 hours only",
        covers: "38 channels, where Schedules Direct has none",
        fetched: "Every hour",
        ok: true,
      },
      {
        id: "g-sd",
        icon: "guide",
        name: "Schedules Direct",
        line: `1 lineup: Antenna, 94110 · ${T.sdLapsed ? "the account lapsed on November 22" : "the account is paid to August 2027"}`,
        covers: "36 of 38 antenna channels · 2 to match",
        fetched: T.sdLapsed
          ? "November 22 · its days run out tonight at 10:00 PM"
          : "Today at 4:30 AM · only the days that changed",
        ok: !T.sdLapsed,
        sd: true,
      },
    ];
    return `${A.areaHead("live-tv", { extra: `<button type="button" class="btn primary" data-lva-addguide>${svg("plus")}Add a guide</button>` })}
      ${tabs("guides")}${flash()}
      <p class="order-line">Each channel takes its programs from one guide: the one chosen in Channels, else the first of its providers’ guides that lists it.</p>
      <ul class="lib-list lva-guides">${g
        .map(
          (x) => `<li class="lib-card lva-guide">
        <div class="lib-head"><span class="lib-kind">${svg(x.icon)}</span><div class="lib-title"><h2>${esc(x.name)}</h2><p>${x.line}</p></div>
          <span class="pill ${x.ok ? "ok" : "bad"}">${x.ok ? "Working" : "Lapsed"}</span>
          <div class="lib-actions"><button type="button" class="btn secondary" data-lva-fetch="${x.id}">${svg("scan")}Fetch now</button>${x.sd ? `<a class="btn quiet" href="#settings/live-tv/guides/sd/lineups">${svg("pencil")}Lineups</a>` : `<button type="button" class="btn quiet" aria-label="Edit ${esc(x.name)}">${svg("pencil")}Edit</button>`}</div></div>
        ${x.sd && T.sdLapsed ? `<div class="notice problem">${svg("alert")}<div><p><strong>Schedules Direct says the account has lapsed.</strong> The guide for your antenna channels ends tonight at 10:00 PM, and their recordings can’t be found after that. Renew it on Schedules Direct’s site, then fetch again.</p></div></div>` : ""}
        <dl class="facts lva-facts"><div><dt>Lists</dt><dd>${x.covers}${x.sd ? ` <a href="#settings/live-tv/guides/sd/match">Match the 2</a>` : ""}</dd></div><div><dt>Fetched</dt><dd>${x.fetched}</dd></div></dl></li>`,
        )
        .join("")}</ul>
      <section class="pb-section lva-sec" aria-labelledby="lva-days-h">
        <div class="pb-head"><h2 id="lva-days-h">Days kept ahead</h2><span class="saved-note" id="lva-saved-days" hidden>${svg("check")}Saved</span></div>
        <div class="row lva-row">${stepper("lva-days", "Days", T.days, 1, 14, "From 1 to 14. More days means recordings are found sooner, and a bigger database: about 60 MB a day for 1,300 channels.")}</div>
      </section>`;
  }
  function addGuideDialog() {
    A.openDialog(
      `<h2 id="adm-dialog-title">Add a guide</h2>${A.closeX()}
      <div class="dialog-lede"><p>Providers’ own guides are added with them. Add another for channels they don’t list, or list badly.</p></div>
      <div class="lva-guide-kinds">
        <button type="button" class="lva-kind-card as-button" data-lva-xmltv>${svg("file")}<strong>XMLTV</strong><small>A guide file, by address or uploaded. Its address can hold a password, so it’s kept as a secret.</small></button>
        <a class="lva-kind-card as-button" href="#settings/live-tv/guides/sd" data-close>${svg("guide")}<strong>Schedules Direct</strong><small>Guide data for antenna, cable and satellite in the US, Canada and other countries it lists. A yearly subscription with them.</small></a>
      </div>`,
      false,
    );
    A.dialogEl().querySelector(".lva-kind-card").focus();
  }

  /* Schedules Direct: sign in, lineups, match stations */

  const LINEUPS = [
    { id: "ant-94110", name: "Antenna", where: "San Francisco, 94110", kind: "Antenna", stations: 38 },
    { id: "xfin-94110", name: "Comcast Xfinity, San Francisco", where: "94110", kind: "Cable", stations: 312 },
    { id: "dtv", name: "DirecTV", where: "National", kind: "Satellite", stations: 640 },
    { id: "att", name: "AT&T U-verse, San Francisco", where: "94110", kind: "Cable", stations: 290 },
  ];
  function sdPage(step) {
    const steps = [
      ["", "Sign in"],
      ["lineups", "Lineups"],
      ["match", "Match stations"],
    ];
    const at = steps.findIndex((s) => s[0] === step);
    const head = `${A.areaHead("live-tv", { title: "Schedules Direct", back: ["#settings/live-tv/guides", "Guides"] })}
      <ol class="lva-steps">${steps.map(([s, t], i) => `<li class="${i < at ? "done" : i === at ? "now" : ""}"${i === at ? ' aria-current="step"' : ""}><span>${i < at ? svg("check") : i + 1}</span>${t}</li>`).join("")}</ol>`;
    if (!step)
      return `${head}
      <form class="lva-sd" id="lva-sd-signin" novalidate>
        <p class="area-line">The guide data TV makers use, for antenna, cable and satellite lineups. It’s a non-profit’s paid service: sign in with your account there.</p>
        <div class="field"><label for="lva-sd-user">Schedules Direct user name</label><input id="lva-sd-user" autocomplete="off" spellcheck="false" value="simon.b"></div>
        <div class="field"><label for="lva-sd-pass">Password</label><div class="control"><input id="lva-sd-pass" type="password" class="has-toggle" autocomplete="off" value="password1"><button type="button" class="reveal" aria-pressed="false" aria-controls="lva-sd-pass">Show</button></div><p class="hint">Bosh sends Schedules Direct only a hash of it, never the password, and keeps both as secrets.</p></div>
        <div class="row-actions"><button class="btn primary">Sign in</button><a class="btn quiet" href="#settings/live-tv/guides">Cancel</a></div>
      </form>`;
    if (step === "lineups") {
      const mine = LINEUPS.filter((l) => T.sd.lineups.includes(l.id));
      return `${head}
        <section class="pb-section lva-sec" aria-labelledby="lva-sd-mine"><div class="pb-head"><h2 id="lva-sd-mine">Your account’s lineups</h2><span class="pill">${mine.length} of 4</span></div>
          <p class="area-sub">Schedules Direct allows 4 on an account; its support raises that on request. A lineup added here is added to the account itself.</p>
          <ul class="lva-lineups">${mine.map((l) => `<li>${svg(l.kind === "Antenna" ? "antenna" : "tv")}<span><strong>${esc(l.name)}</strong><small>${esc(l.kind)} · ${esc(l.where)} · ${l.stations} stations</small></span><button type="button" class="btn quiet danger" data-lva-sd-drop="${l.id}">Remove</button></li>`).join("") || '<li class="lva-none">None yet.</li>'}</ul></section>
        <section class="pb-section lva-sec" aria-labelledby="lva-sd-find"><div class="pb-head"><h2 id="lva-sd-find">Add a lineup</h2></div>
          <form class="row lva-row" id="lva-sd-search" novalidate><div class="field"><label for="lva-sd-country">Country</label><div class="control"><select id="lva-sd-country"><option>United States</option><option>Canada</option><option>United Kingdom</option><option>Germany</option></select>${svg("down", "chev")}</div></div>
            <div class="field"><label for="lva-sd-zip">Postal code</label><input id="lva-sd-zip" value="94110" inputmode="numeric" autocomplete="postal-code"></div><button class="btn secondary">${svg("search")}Find lineups</button></form>
          <ul class="lva-lineups">${LINEUPS.filter((l) => !T.sd.lineups.includes(l.id))
            .map(
              (l) =>
                `<li>${svg(l.kind === "Antenna" ? "antenna" : "tv")}<span><strong>${esc(l.name)}</strong><small>${esc(l.kind)} · ${esc(l.where)} · ${l.stations} stations</small></span><button type="button" class="btn secondary small" data-lva-sd-add="${l.id}"${mine.length >= 4 ? ' aria-disabled="true"' : ""}>Add</button></li>`,
            )
            .join("")}</ul></section>
        <div class="row-actions"><a class="btn primary" href="#settings/live-tv/guides/sd/match">Next: match stations</a></div>`;
    }
    // Matching: by channel number, then call sign; the rest are asked.
    const rows = [
      ["kbsh", "KBSH (2.1)", "number"],
      ["metro", "KMTR (4.1)", "number"],
      ["seven", "KSVN (7.1)", "number"],
      ["public", "KPUB (13.1)", "call sign"],
      ["x1", null, "ask", "20.1 Azteca"],
      ["x2", null, "ask", "26.3 Retro TV"],
    ];
    const stationOpts = [
      "KAZT-DT (20.1, Azteca)",
      "KAZT-DT2 (20.2)",
      "KTSF (26.1)",
      "KTSF3 (26.3, Retro)",
      "KCSM (60.1)",
    ];
    return `${head}
      <p class="area-line">Bosh matched the antenna lineup’s stations to your tuner’s channels by number, then by call sign. Choose the 2 it couldn’t, or leave them without a guide.</p>
      <table class="lva-match"><thead><tr><th scope="col">Your channel</th><th scope="col">Schedules Direct station</th><th scope="col"><span class="adm-sr">How</span></th></tr></thead><tbody>
      ${rows
        .map(([id, st, how, name]) => {
          const c = L.chById(id);
          const label = c ? `${c.num} ${c.name}` : name;
          const chosen = T.sd.matched[id];
          return `<tr class="${how === "ask" && !chosen ? "is-ask" : ""}"><th scope="row">${c ? L.logo(c) : `<span class="lv-logo tone-2" aria-hidden="true">${esc(name.split(" ")[1].slice(0, 2))}</span>`}<span>${esc(label)}</span></th>
          <td>${how === "ask" ? `<div class="field"><label class="adm-sr" for="lva-m-${id}">Station for ${esc(label)}</label><div class="control"><select id="lva-m-${id}" data-lva-match="${id}"><option value="">Choose a station</option>${stationOpts.map((o) => `<option${chosen === o ? " selected" : ""}>${esc(o)}</option>`).join("")}<option value="none"${chosen === "none" ? " selected" : ""}>Leave without a guide</option></select>${svg("down", "chev")}</div></div>` : esc(st)}</td>
          <td>${how === "ask" ? (chosen ? '<span class="pill ok">Chosen</span>' : '<span class="pill caution-pill">To match</span>') : `<span class="pill">By ${how}</span>`}</td></tr>`;
        })
        .join("")}
      </tbody></table>
      <div class="row-actions"><button type="button" class="btn primary" data-lva-sd-done>Save and fetch the guide</button><a class="btn quiet" href="#settings/live-tv/guides">Later</a></div>`;
  }

  /* The lineup: channels and their feeds */

  // The lineup a filter picks out, in number order.
  const PER_PAGE = 50;
  function matching(f = T.filter) {
    const st = (c) => (hid(c) ? "hidden" : c.offline ? "offline" : !c.guide ? "noguide" : "shown");
    const find = f.find.trim().toLowerCase();
    return lineup()
      .filter(
        (c) =>
          (f.provider === "all" || c.feeds.some((x) => x.prov === f.provider)) &&
          (f.region === "all" || rKey(chRegion(c)) === f.region) &&
          (f.group === "all" || c.group === f.group) &&
          (f.state === "all" ||
            (f.state === "shown" ? !hid(c) : f.state === "noguide" ? !c.guide : st(c) === f.state)) &&
          (!find || c.name.toLowerCase().includes(find) || c.num.startsWith(find)),
      )
      .sort((a, b) => parseFloat(a.num) - parseFloat(b.num));
  }
  // Pages: Previous, the first, the last and the ones beside this one, Next.
  function pager(total, page) {
    const pages = Math.ceil(total / PER_PAGE);
    if (pages <= 1) return "";
    const nums = [...new Set([1, page - 1, page, page + 1, pages])]
      .filter((x) => x >= 1 && x <= pages)
      .sort((a, b) => a - b);
    let prev = 0;
    const items = [];
    for (const x of nums) {
      if (x - prev > 1) items.push('<li class="lva-gap" aria-hidden="true">…</li>');
      items.push(
        `<li><button type="button" class="lva-pg${x === page ? " is-now" : ""}" data-lva-page="${x}"${x === page ? ' aria-current="page"' : ""} aria-label="Page ${x}">${num(x)}</button></li>`,
      );
      prev = x;
    }
    return `<nav class="lva-pager" aria-label="Pages of channels"><button type="button" class="btn quiet small" data-lva-page="${page - 1}"${page === 1 ? ' aria-disabled="true"' : ""}>${svg("left")}Previous</button><ol>${items.join("")}</ol><button type="button" class="btn quiet small" data-lva-page="${page + 1}"${page === pages ? ' aria-disabled="true"' : ""}>Next${svg("right")}</button></nav>`;
  }
  // Everything matching is chosen with exceptions: a row unticked after it stays out.
  const isPicked = (id) => (T.selAll ? !T.selAll.except.has(id) : T.selected.has(id));
  const chosenIds = () =>
    T.selAll
      ? matching()
          .map((c) => c.id)
          .filter((id) => !T.selAll.except.has(id))
      : [...T.selected];
  const chosenCount = () => (T.selAll ? T.selAll.count - T.selAll.except.size : T.selected.size);
  function channelsPage() {
    const f = T.filter,
      all = lineup(),
      large = big() && !!prov("globe");
    // A large lineup opens on what's shown, not 25,000 rows.
    if (large && !T.bigInit) {
      T.bigInit = true;
      if (f.state === "all") f.state = "shown";
    }
    const st = (c) => (hid(c) ? "hidden" : c.offline ? "offline" : !c.guide ? "noguide" : "shown");
    // The states' counts are for the whole filter (all but the state itself), never the page.
    const base = matching({ ...f, state: "all" });
    const counts = {
      all: base.length,
      shown: base.filter((c) => !hid(c)).length,
      hidden: base.filter((c) => hid(c)).length,
      noguide: base.filter((c) => !c.guide).length,
      offline: base.filter((c) => c.offline).length,
    };
    const list = matching();
    const pages = Math.max(1, Math.ceil(list.length / PER_PAGE));
    T.page = Math.min(Math.max(1, T.page), pages);
    const from = (T.page - 1) * PER_PAGE,
      onPage = large ? list.slice(from, from + PER_PAGE) : list;
    const sel = [...T.selected],
      count = chosenCount();
    const pageAll = onPage.length > 0 && onPage.every((c) => isPicked(c.id));
    const row = (c) => {
      const open = !!T.open[c.id],
        h = hid(c),
        picked = isPicked(c.id);
      return `<li class="lva-ch${h ? " is-hidden" : ""}${picked ? " is-picked" : ""}">
        <div class="lva-ch-main">
          <label class="lva-pick"><input type="checkbox" data-lva-pick="${c.id}"${picked ? " checked" : ""}><span class="adm-sr">Choose ${esc(c.name)}</span></label>
          ${L.logo(c)}
          <span class="lva-ch-name"><strong><b>${esc(c.num)}</b> ${esc(c.name)}</strong><small>${esc(c.group)}</small></span>
          <span class="lva-ch-guide">${c.guide ? `<small>Guide</small>${esc(guideName(c))}` : `<span class="pill caution-pill">No guide</span>`}</span>
          <span class="lva-ch-tags">${h ? `<span class="pill">${svg("eyeOff")}Hidden</span>` : ""}${c.offline ? `<span class="pill">${svg("offline")}Offline</span>` : ""}${c.apart?.length ? `<span class="pill" title="Kept apart from ${esc(c.apart.map((id) => lineup().find((x) => x.id === id)?.name).join(", "))}">${svg("apart")}Kept apart</span>` : ""}</span>
          <button type="button" class="btn quiet lva-feeds-btn" data-lva-open="${c.id}" aria-expanded="${open}" aria-controls="lva-f-${c.id}">${c.feeds.length} ${c.feeds.length === 1 ? "feed" : "feeds"}${svg("down", "chev")}</button>
          <button type="button" class="icon-btn" data-lva-chedit="${c.id}" aria-label="Edit ${esc(c.name)}">${svg("pencil")}</button>
        </div>
        <ul class="lva-feeds" id="lva-f-${c.id}"${open ? "" : " hidden"}>${c.feeds
          .map((x, i) => {
            const s = feedState(c, x);
            return `<li>
          <span class="lva-feed-prov">${svg(kindIcon[prov(x.prov).kind])}${esc(prov(x.prov).name)}</span>
          <span class="mono lva-feed-name">${esc(FEED_NAMES[x.prov](c, x.q))}</span>
          <span class="pill">${esc(x.q)}</span>
          <span class="lva-feed-state is-${s.replace(" ", "-")}">${s === "in use" ? "In use" : s === "offline" ? "Offline" : "Online"}</span>
          ${c.feeds.length > 1 ? `<button type="button" class="btn quiet small" data-lva-split="${c.id}" data-feed="${i}">${svg("split")}Split off</button>` : "<span></span>"}</li>`;
          })
          .join("")}</ul>
      </li>`;
    };
    const opt = (v, t, cur) => `<option value="${esc(v)}"${v === cur ? " selected" : ""}>${esc(t)}</option>`;
    // With a region chosen, its groups; without, only the groups that aren't a region's.
    const regionGroups =
      f.region === "all"
        ? null
        : f.region === "-"
          ? [...ALL_GROUPS, ...(byRegion.get("") || []).map((g) => g.name)]
          : (byRegion.get(f.region) || []).map((g) => g.name);
    const groupOpts = large
      ? regionGroups
        ? regionGroups.map((g) => opt(g, g, f.group)).join("")
        : ""
      : ALL_GROUPS.map((g) => opt(g, g, f.group)).join("");
    const filters = large
      ? `<div class="lva-filters lva-filters-4">
        <div class="field"><label for="lva-f-prov">Provider</label><div class="control"><select id="lva-f-prov" data-lva-filter="provider">${opt("all", "Every provider", f.provider)}${T.providers.map((p) => opt(p.id, p.name, f.provider)).join("")}</select>${svg("down", "chev")}</div></div>
        <div class="field"><label for="lva-f-region">Region</label><div class="control"><select id="lva-f-region" data-lva-filter="region">${opt("all", "Every region", f.region)}${REGION_LIST.map((r) => opt(rKey(r.code), `${r.name}${r.code ? ` (${r.code})` : ""} · ${num(r.code ? r.channels : sumCh(byRegion.get("") || []) + lineup().filter((c) => !c.big).length)}`, f.region)).join("")}</select>${svg("down", "chev")}</div></div>
        <div class="field"><label for="lva-f-group">Group</label><div class="control"><select id="lva-f-group" data-lva-filter="group"${regionGroups ? "" : ' disabled aria-describedby="lva-f-group-h"'}>${opt("all", "Every group", f.group)}${groupOpts}</select>${svg("down", "chev")}</div>${regionGroups ? "" : '<p class="hint" id="lva-f-group-h">Choose a region for its groups.</p>'}</div>
        <div class="field lva-f-find"><label for="lva-f-find">Name or number</label><input id="lva-f-find" type="search" value="${esc(f.find)}" data-lva-find autocomplete="off"></div>
      </div>`
      : `<div class="lva-filters">
        <div class="field"><label for="lva-f-prov">Provider</label><div class="control"><select id="lva-f-prov" data-lva-filter="provider">${opt("all", "Every provider", f.provider)}${T.providers.map((p) => opt(p.id, p.name, f.provider)).join("")}</select>${svg("down", "chev")}</div></div>
        <div class="field"><label for="lva-f-group">Group</label><div class="control"><select id="lva-f-group" data-lva-filter="group">${opt("all", "Every group", f.group)}${groupOpts}</select>${svg("down", "chev")}</div></div>
        <div class="field lva-f-find"><label for="lva-f-find">Name or number</label><input id="lva-f-find" type="search" value="${esc(f.find)}" data-lva-find autocomplete="off"></div>
      </div>`;
    const tooMany = count > 10;
    const bulk = large
      ? `<div class="lva-bulk" ${count ? "" : "hidden"} role="region" aria-label="Chosen channels"><strong>${num(count)} chosen${T.selAll ? (T.selAll.except.size ? `, everything matching but ${num(T.selAll.except.size)}` : ", everything matching") : ""}</strong>
        <button type="button" class="btn secondary small" data-lva-merge${count < 2 || tooMany ? ' aria-disabled="true"' : ""}${tooMany ? ' aria-describedby="lva-merge-why"' : ""}>${svg("merge")}Merge into one channel</button>
        <button type="button" class="btn secondary small" data-lva-hide>${svg("eyeOff")}Hide</button>
        <button type="button" class="btn secondary small" data-lva-show>${svg("eye")}Show</button>
        <button type="button" class="btn quiet small" data-lva-unpick>Clear</button>${tooMany ? '<small class="lva-why" id="lva-merge-why">Merge takes 2 to 10 channels: one channel’s feeds, from different providers.</small>' : ""}</div>`
      : `<div class="lva-bulk" ${sel.length ? "" : "hidden"} role="region" aria-label="Chosen channels"><strong>${sel.length} chosen</strong>
        <button type="button" class="btn secondary small" data-lva-merge${sel.length < 2 ? ' aria-disabled="true"' : ""}>${svg("merge")}Merge into one channel</button>
        <button type="button" class="btn secondary small" data-lva-hide>${svg("eyeOff")}Hide</button>
        <button type="button" class="btn quiet small" data-lva-unpick>Clear</button></div>`;
    const provLine = f.provider === "all" ? "" : `${esc(prov(f.provider)?.name || "")}: `;
    const line = large
      ? `<div class="lva-countrow"><label class="lva-pickpage"><input type="checkbox" data-lva-pickpage${pageAll ? " checked" : ""}${!onPage.length ? " disabled" : ""}><span>Choose this page</span></label>
        ${pageAll && !T.selAll && list.length > onPage.length ? `<button type="button" class="link-btn" data-lva-pickall>Choose all ${num(list.length)} matching</button>` : ""}
        <p class="order-line lva-count">${list.length ? `Showing ${num(from + 1)}–${num(from + onPage.length)} of ${num(list.length)} matching` : "None matching"} <span class="adm-muted">(${provLine}${num(counts.shown)} shown, ${num(counts.hidden)} hidden)</span></p></div>`
      : `<p class="order-line">${list.length} of ${all.length} channels · feeds of the same channel are merged by their guide channel. Merging, splitting and keeping apart are kept through every refresh.</p>`;
    return `${A.areaHead("live-tv")}${tabs("channels")}${flash()}
      ${filters}
      <fieldset class="seg lva-states"><legend class="adm-sr">Show</legend><div class="seg-track">${[
        ["all", "All"],
        ["shown", "Shown"],
        ["hidden", "Hidden"],
        ["noguide", "No guide"],
        ["offline", "Offline"],
      ]
        .map(
          ([v, t]) =>
            `<label><input type="radio" name="lva-state" value="${v}"${f.state === v ? " checked" : ""}><span>${t} <small>${num(counts[v])}</small></span></label>`,
        )
        .join("")}</div></fieldset>
      ${f.state === "noguide" ? `<div class="notice trouble">${svg("guide")}<p><strong>${num(counts.noguide)} channels have no guide channel.</strong> None of your guides lists them by their provider’s id, or by a name Bosh is sure of. Choose one for each with Edit, or leave them without a guide: they still play.</p></div>` : ""}
      ${bulk}
      ${line}
      ${list.length ? `<ul class="lva-chs">${onPage.map(row).join("")}</ul>${large ? pager(list.length, T.page) : ""}` : `<div class="empty-state">${svg("search")}<h2>No channels match</h2><p>Try another provider, ${large ? "region, " : ""}group or name.</p><button type="button" data-lva-reset>Show every channel</button></div>`}`;
  }
  function editChannelDialog(id) {
    const c = lineup().find((x) => x.id === id);
    const guides = ["", "sd", "xmltv", "iptv"];
    A.openDialog(
      `<h2 id="adm-dialog-title">${esc(c.name)}</h2>${A.closeX()}
      <form class="dialog-form lva-chform" novalidate>
        <div class="row lva-row"><div class="field lva-num"><label for="lva-c-num">Number</label><input id="lva-c-num" value="${esc(c.num)}" inputmode="decimal"></div>
          <div class="field grow"><label for="lva-c-name">Name</label><input id="lva-c-name" value="${esc(c.name)}"><p class="hint">From ${esc(prov(c.feeds[0].prov).name)}, its first feed. Yours stays through refreshes.</p></div></div>
        <div class="field"><span class="lva-label" id="lva-c-logo-l">Logo</span><div class="lva-logo-row" role="group" aria-labelledby="lva-c-logo-l">${L.logo(c)}<button type="button" class="btn secondary small">Choose a picture…</button><button type="button" class="btn quiet small">Use the provider’s</button></div></div>
        <div class="field"><label for="lva-c-group">Group</label><div class="control"><select id="lva-c-group">${(c.big ? (byRegion.get(chRegion(c)) || []).map((g) => g.name) : ALL_GROUPS).map((g) => `<option${g === c.group ? " selected" : ""}>${esc(g)}</option>`).join("")}</select>${svg("down", "chev")}</div></div>
        <div class="field"><label for="lva-c-guide">Guide channel</label><div class="control"><select id="lva-c-guide" aria-describedby="lva-c-guide-h">${guides.map((g) => `<option value="${g}"${g === (c.guide || "") ? " selected" : ""}>${g ? esc(guideName({ ...c, guide: g })) : "None: no guide"}</option>`).join("")}</select>${svg("down", "chev")}</div><p class="hint" id="lva-c-guide-h">Its programs come from here. Feeds pointing to the same guide channel are merged into one channel.</p></div>
        ${A.sw("lva-c-hidden", "Hidden", hid(c), "Nobody watches a hidden channel, and it’s never shared.")}
        <div class="field lva-apart"><span class="lva-label">Kept apart from</span>${c.apart?.length ? `<ul>${c.apart.map((a) => `<li>${esc(lineup().find((x) => x.id === a)?.name || a)} <button type="button" class="link-btn">Stop keeping apart</button></li>`).join("")}</ul>` : '<p class="hint">No other channel. Split a feed off, or merge, to change what’s together.</p>'}</div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary" data-lva-chsave="${c.id}">Save</button></div>
      </form>`,
      false,
    );
    A.editing();
    A.dialogEl().querySelector("#lva-c-num").focus();
  }
  function splitDialog(id, i) {
    const c = lineup().find((x) => x.id === id),
      f = c.feeds[i];
    A.openDialog(
      `<h2 id="adm-dialog-title">Split this feed off ${esc(c.name)}?</h2>${A.closeX()}
      <div class="dialog-lede"><p><span class="mono">${esc(FEED_NAMES[f.prov](c, f.q))}</span> from ${esc(prov(f.prov).name)} becomes a channel of its own, with the same name to start with. Use it when a feed is really another channel, like a 4K channel that only shows events.</p></div>
      <form class="dialog-form" novalidate>
        <label class="lva-check"><input type="checkbox" checked id="lva-apart"><span>Keep them apart for good<small>So a refresh never merges them again, even if their guide channels match</small></span></label>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary" data-lva-dosplit="${c.id}">Split it off</button></div></form>`,
      false,
    );
    A.dialogEl().querySelector("#lva-apart").focus();
  }
  function mergeDialog() {
    const list = [...T.selected].map((id) => lineup().find((x) => x.id === id));
    A.openDialog(
      `<h2 id="adm-dialog-title">Merge ${list.length} channels into one?</h2>${A.closeX()}
      <div class="dialog-lede"><p>Their feeds become one channel’s, picked in your providers’ order, and the merge is kept through refreshes. Choose which channel’s name, number and guide it keeps.</p></div>
      <form class="dialog-form" novalidate><fieldset class="choice"><legend>Keep</legend>${list.map((c, i) => `<label><input type="radio" name="lva-keep" value="${c.id}"${i === 0 ? " checked" : ""}><span>${esc(c.num)} ${esc(c.name)}<small>${c.feeds.length} ${c.feeds.length === 1 ? "feed" : "feeds"} · ${c.guide ? esc(guideName(c)) : "no guide"}</small></span></label>`).join("")}</fieldset>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary" data-lva-domerge>Merge</button></div></form>`,
      false,
    );
    A.dialogEl().querySelector("input").focus();
  }

  /* Groups */

  function groupsPage() {
    const order = T.groupOrder || ALL_GROUPS;
    const chs = (g) => lineup().filter((c) => c.group === g).length;
    return `${A.areaHead("live-tv")}${tabs("groups")}${flash()}
      <p class="order-line" id="lva-g-help">Everyone sees groups in this order, after their own Favorites and Recently watched: in the guide, the channel grid and their Jellyfin apps. ${T.groupOrder ? '<button type="button" class="link-btn" data-lva-gorder-reset>Use the providers’ order again</button>' : "It’s the providers’ own order until you move one."}</p>
      <div class="lva-bulk" ${T.gPicked?.size ? "" : "hidden"} role="region" aria-label="Chosen groups"><strong>${T.gPicked?.size || 0} chosen</strong><button type="button" class="btn secondary small" data-lva-gmerge${(T.gPicked?.size || 0) < 2 ? ' aria-disabled="true"' : ""}>${svg("merge")}Merge</button><button type="button" class="btn quiet small" data-lva-gunpick>Clear</button></div>
      ${
        big() && prov("globe")
          ? `<h2 class="lvc-subhead">From ${esc(
              T.providers
                .filter((p) => !p.big)
                .map((p) => p.name)
                .join(", ")
                .replace(/, ([^,]*)$/, " and $1"),
            )}</h2>`
          : ""
      }
      <ol class="lva-groups" aria-describedby="lva-g-help">${order
        .map((g, i) => {
          const hidden = T.hiddenGroups.has(g);
          const from = (GROUP_FROM[g] || []).filter(([p]) => prov(p));
          return `<li class="lva-group${hidden ? " is-hidden" : ""}">
          <span class="grip" aria-hidden="true">${svg("grip")}</span>
          <label class="lva-pick"><input type="checkbox" data-lva-gpick="${esc(g)}"${T.gPicked?.has(g) ? " checked" : ""}><span class="adm-sr">Choose ${esc(g)}</span></label>
          <span class="lva-g-name"><strong>${esc(g)}</strong><small>${chs(g)} ${chs(g) === 1 ? "channel" : "channels"} ${from.length ? ` · from ${from.map(([p, n]) => `${esc(possessive(prov(p).name, "’"))} <span class="mono">${esc(n)}</span>`).join(" and ")}${from.length > 1 ? " (merged)" : ""}` : ""}</small></span>
          <button type="button" class="btn quiet small" data-lva-rename="${esc(g)}">${svg("pencil")}Rename</button>
          <div class="switch-row lva-gshow"><label class="switch" for="lva-g-${i}"><input type="checkbox" role="switch" id="lva-g-${i}" data-lva-gshow="${esc(g)}"${hidden ? "" : " checked"}><span class="track" aria-hidden="true"></span><span class="switch-label">Shown</span></label></div>
          <div class="lib-order" role="group" aria-label="Order"><button type="button" class="icon-btn" data-lva-gmove="${esc(g)}" data-by="-1" aria-label="Move ${esc(g)} up"${i === 0 ? ' aria-disabled="true"' : ""}>${svg("up")}</button><button type="button" class="icon-btn" data-lva-gmove="${esc(g)}" data-by="1" aria-label="Move ${esc(g)} down"${i === order.length - 1 ? ' aria-disabled="true"' : ""}>${svg("down")}</button></div>
        </li>`;
        })
        .join("")}</ol>
      ${big() && prov("globe") ? bigGroups() : ""}
      <section class="pb-section lva-sec" aria-labelledby="lva-az-h">
        <div class="pb-head"><h2 id="lva-az-h">Providers’ order</h2></div>
        <p class="area-sub">Many providers order their groups on purpose: their own country first, then sports, news, movies. For one that lists them in no sensible order, sort its groups A to Z, in the places its groups take.</p>
        ${T.providers.map((p) => A.sw(`lva-az-${p.id}`, `Sort ${esc(possessive(p.name, "’"))} groups A to Z`, T.sortAZ[p.id], `${p.groups} ${p.groups === 1 ? "group" : "groups"}`)).join("")}
      </section>`;
  }

  // A large provider's groups, by region: shown or hidden a region or a group at a time, and where profiles start.
  const START_MAX = 8;
  function bigGroups() {
    const U = T.gUI,
      find = U.find.trim().toLowerCase();
    const shownGs = B.groups.filter((g) => gShown(g.name));
    const stateOk = (g) => U.state === "all" || (U.state === "shown") === gShown(g.name);
    const counts = { all: B.groups.length, shown: shownGs.length, hidden: B.groups.length - shownGs.length };
    let listed = 0;
    const rows = REGION_LIST.map((r) => {
      const gs = byRegion.get(r.code) || [];
      const regionHit = !find || r.name.toLowerCase().includes(find) || r.code.toLowerCase() === find;
      const hits = gs.filter((g) => stateOk(g) && (regionHit || g.name.toLowerCase().includes(find)));
      if (!hits.length) return "";
      const on = gs.filter((g) => gShown(g.name)),
        k = rKey(r.code);
      const open = U.open.has(k) || (!!find && !regionHit);
      const show = open ? hits.slice(0, Math.max(0, 300 - listed)) : [];
      listed += show.length;
      return `<li class="lvc-region lvc-gregion${on.length ? " is-on" : ""}">
        <div class="lvc-rhead">
          <button type="button" class="lvc-rtoggle" data-lvc-gopen="${k}" aria-expanded="${open}" aria-controls="lvc-gg-${k}">
            <span class="lvc-code" aria-hidden="true">${r.code || "—"}</span>
            <span class="lvc-rname"><strong>${esc(r.name)}</strong><small>${num(on.length)} of ${many(gs.length, "group")} shown · ${num(sumCh(on))} of ${many(sumCh(gs), "channel")}</small></span>
            ${svg("down", "chev")}</button>
          <span class="lvc-ractions"><button type="button" class="btn quiet small" data-lvc-rshow="${k}"${on.length === gs.length ? ' aria-disabled="true"' : ""} aria-label="Show every group in ${esc(r.name)}">Show all</button><button type="button" class="btn quiet small" data-lvc-rhide="${k}"${on.length ? "" : ' aria-disabled="true"'} aria-label="Hide every group in ${esc(r.name)}">Hide all</button></span>
        </div>
        <ul class="lvc-groups lvc-glist" id="lvc-gg-${k}"${open ? "" : " hidden"}>${show
          .map((g) => {
            const sh = gShown(g.name),
              start = B.picks.includes(g.name),
              id = "lvc-sw-" + B.groups.indexOf(g);
            return `<li class="${sh ? "" : "is-hidden"}"><span class="lvc-gname"><span class="mono">${esc(g.name)}</span><small>${many(g.count, "channel")}</small></span>
            <button type="button" class="btn quiet small lvc-start${start ? " is-on" : ""}" data-lvc-start="${esc(g.name)}" aria-pressed="${start}"${!start && (!sh || B.picks.length >= START_MAX) ? ' aria-disabled="true"' : ""} title="${!sh ? "Show it first" : !start && B.picks.length >= START_MAX ? `Up to ${START_MAX}` : ""}">${svg("home")}Start here</button>
            <div class="switch-row lva-gshow"><label class="switch" for="${id}"><input type="checkbox" role="switch" id="${id}" data-lvc-gsw="${esc(g.name)}"${sh ? " checked" : ""}><span class="track" aria-hidden="true"></span><span class="switch-label">Shown</span></label></div></li>`;
          })
          .join(
            "",
          )}${open && show.length < hits.length ? `<li class="lvc-more">${num(hits.length - show.length)} more. Narrow the search to see them.</li>` : ""}</ul>
      </li>`;
    }).join("");
    return `<section class="pb-section lva-sec lvc-gsec" aria-labelledby="lvc-gh">
        <div class="pb-head"><h2 id="lvc-gh">Globe IPTV’s groups</h2><span class="pill">${num(counts.shown)} of ${num(counts.all)} shown</span></div>
        <p class="area-sub">${num(sumCh(shownGs))} of ${num(sumCh(B.groups))} channels shown, by region from the start of each group’s name. A hidden group is kept: nobody sees it until it’s shown. New groups from a large lineup wait here for you to look over. <a href="#settings/live-tv/providers/globe/choose">Choose them region by region, as on import</a></p>
        <div class="lvc-startbox">
          <h3 id="lvc-start-h" tabindex="-1">Start here</h3>
          <p class="hint">Where a profile’s guide starts until it pins groups of its own. Up to ${START_MAX}, from the shown groups.</p>
          <ul class="lbl-chips" aria-labelledby="lvc-start-h">${B.picks.map((g) => `<li class="lbl-chip show">${svg("home")}<span>${esc(g)}</span><button type="button" class="lbl-x" data-lvc-unstart="${esc(g)}" aria-label="Stop starting on ${esc(g)}">${svg("close")}</button></li>`).join("") || '<li class="lbl-none">None: profiles start on Favorites and Recently watched</li>'}</ul>
        </div>
        <div class="lvc-tools">
          <div class="field lvc-find"><label for="lvc-gfind">Find a region or group</label><input id="lvc-gfind" type="search" value="${esc(U.find)}" data-lvc-gfind autocomplete="off"></div>
          <fieldset class="seg lvc-gstates"><legend class="adm-sr">Show</legend><div class="seg-track">${[
            ["all", "All"],
            ["shown", "Shown"],
            ["hidden", "Hidden"],
          ]
            .map(
              ([v, t]) =>
                `<label><input type="radio" name="lvc-gstate" value="${v}"${U.state === v ? " checked" : ""}><span>${t} <small>${num(counts[v])}</small></span></label>`,
            )
            .join("")}</div></fieldset>
        </div>
        ${rows ? `<ul class="lvc-regions" aria-label="Globe IPTV’s regions">${rows}</ul>` : `<div class="empty-state">${svg("search")}<h2>No group matches</h2><p>Try a country’s name, its two letters, or a kind of group.</p></div>`}
      </section>`;
  }

  /* ---------- Wiring ---------- */

  function page(parts) {
    const [, , sub = "", a = "", b = "", c = ""] = parts;
    syncBig();
    if (sub === "providers" && a === "new" && c === "choose") return choosePage(true);
    if (sub === "providers" && a === "globe" && b === "choose" && big()) return choosePage(false);
    if (sub === "providers" && a === "new") return addPage(b, c === "large");
    if (sub === "guides" && a === "sd") return sdPage(b);
    if (sub === "guides") return guidesPage();
    if (sub === "channels") return channelsPage();
    if (sub === "groups") return groupsPage();
    return providersPage();
  }
  function mount(parts) {
    T.flash = "";
    setMixed();
    if (parts[2] === "providers" && parts[3] === "new" && (parts[4] || T.add.kind) === "hdhomerun" && !T.add.found)
      A.later(() => {
        T.add.found = true;
        if (location.hash.includes("/providers/new")) redraw("[name=lva-kind]:checked");
      }, 1200);
  }
  const redraw = (focusSel) => {
    const y = scrollY;
    route();
    scrollTo(0, y);
    setMixed();
    if (focusSel) view.querySelector(focusSel)?.focus({ preventScroll: true });
  };
  window.boshAreas ||= {};
  window.boshAreas["live-tv"] = {
    page,
    mount,
    title: (parts) =>
      parts[5] === "choose"
        ? "Choose what to bring in"
        : parts[4] === "choose"
          ? "Choose groups"
          : parts[3] === "new"
            ? "Add a provider"
            : parts[3] === "sd"
              ? "Schedules Direct"
              : "Live TV",
  };

  document.addEventListener("click", (e) => {
    if (!location.hash.startsWith("#settings/live-tv") && !A.dialogEl()?.open) return;
    const t = e.target;
    // The chooser: a region's groups, quick choices, and done.
    const co = t.closest("[data-lvc-open]");
    if (co && T.choose) {
      const k = co.dataset.lvcOpen;
      T.choose.open.has(k) ? T.choose.open.delete(k) : T.choose.open.add(k);
      redraw(`[data-lvc-open="${k}"]`);
      return;
    }
    const go = t.closest("[data-lvc-gopen]");
    if (go) {
      const k = go.dataset.lvcGopen;
      T.gUI.open.has(k) ? T.gUI.open.delete(k) : T.gUI.open.add(k);
      redraw(`[data-lvc-gopen="${k}"]`);
      return;
    }
    const rs = t.closest("[data-lvc-rshow], [data-lvc-rhide]");
    if (rs && rs.getAttribute("aria-disabled") !== "true") {
      const show = rs.matches("[data-lvc-rshow]"),
        k = show ? rs.dataset.lvcRshow : rs.dataset.lvcRhide,
        gs = byRegion.get(rCode(k)) || [];
      explicit();
      gs.forEach((g) => (show ? B.shown.add(g.name) : B.shown.delete(g.name)));
      if (!show) B.picks.splice(0, B.picks.length, ...B.picks.filter((p) => B.shown.has(p)));
      L.clearPrograms?.();
      redraw(`[data-lvc-${show ? "rhide" : "rshow"}="${k}"]`);
      A.say(
        `${rName(rCode(k))}: ${show ? `all ${many(gs.length, "group")} shown` : "every group hidden, and kept"}. Saved.`,
      );
      return;
    }
    const sh = t.closest("[data-lvc-start]");
    if (sh) {
      const g = sh.dataset.lvcStart,
        on = B.picks.includes(g);
      if (!on && sh.getAttribute("aria-disabled") === "true") {
        A.say(!gShown(g) ? "Show this group first." : `Up to ${START_MAX} groups start here. Take one off first.`);
        return;
      }
      on ? B.picks.splice(B.picks.indexOf(g), 1) : B.picks.push(g);
      redraw(`[data-lvc-start="${CSS.escape(g)}"]`);
      A.say(on ? `${g} isn’t a starting group now. Saved.` : `Profiles start on ${g} too. Saved.`);
      return;
    }
    const us = t.closest("[data-lvc-unstart]");
    if (us) {
      const g = us.dataset.lvcUnstart;
      B.picks.splice(B.picks.indexOf(g), 1);
      redraw("#lvc-start-h");
      A.say(`${g} isn’t a starting group now. Saved.`);
      return;
    }
    const cq = t.closest("[data-lvc-quick]");
    if (cq && T.choose) {
      const all = cq.dataset.lvcQuick === "country";
      T.choose.sel = new Set(all ? B.groups.filter(startDefault).map((g) => g.name) : []);
      redraw(`[data-lvc-quick="${cq.dataset.lvcQuick}"]`);
      A.say(all ? "Chosen: the United States, without its adult, shopping and radio groups." : "Nothing chosen.");
      return;
    }
    const cd = t.closest("[data-lvc-done]");
    if (cd && T.choose && cd.getAttribute("aria-disabled") !== "true") {
      const isNew = cd.dataset.lvcDone === "new",
        sel = T.choose.sel,
        gs = B.groups.filter((g) => sel.has(g.name)),
        ch = sumCh(gs),
        rest = sumCh(B.groups) - ch;
      B.shown.clear();
      sel.forEach((g) => B.shown.add(g));
      L.S.big = "chosen";
      for (const [id] of T.bigHidden) if (!sel.has(B.byId(id)?.group)) T.bigHidden.delete(id);
      T.choose = null;
      L.clearPrograms?.();
      T.flash = isNew
        ? `Added Globe IPTV. Bringing in ${num(ch)} channels in ${many(gs.length, "group")}: they show in the guide in a minute or two. The other ${num(rest)} are kept, hidden.`
        : `Saved. ${num(ch)} channels shown, in ${many(gs.length, "group")}; ${num(rest)} hidden.`;
      location.hash = "#settings/live-tv";
      return;
    }
    const test = t.closest("[data-lva-test]");
    if (test && test.getAttribute("aria-disabled") !== "true") {
      const id = test.dataset.lvaTest;
      T.testing[id] = true;
      delete T.tested[id];
      redraw(`[data-lva-test="${id}"]`);
      A.say("Testing.");
      return A.later(() => {
        delete T.testing[id];
        T.tested[id] =
          id === "m3u"
            ? {
                ok: false,
                text: "Couldn’t read the playlist: its address answered 503, busy. The provider may be down; try again later.",
              }
            : id === "hdhr"
              ? { ok: true, text: "The tuner answered: 4 tuners, 3 free, 38 channels. Its signal on 7.1 is 92%." }
              : {
                  ok: true,
                  text: "Signed in. Active until March 3, 2027 · 2 connections, 1 in use · 1,284 channels in 41 groups.",
                };
        redraw(`[data-lva-test="${id}"]`);
        A.say(T.tested[id].text);
      }, 1100);
    }
    const mv = t.closest("[data-lva-move]");
    if (mv && mv.getAttribute("aria-disabled") !== "true") {
      const i = T.providers.findIndex((p) => p.id === mv.dataset.lvaMove),
        j = i + Number(mv.dataset.by);
      [T.providers[i], T.providers[j]] = [T.providers[j], T.providers[i]];
      redraw(`[data-lva-move="${mv.dataset.lvaMove}"][data-by="${mv.dataset.by}"]`);
      A.say(`Moved. ${T.providers.map((p) => p.name).join(", then ")}.`);
      return;
    }
    const ed = t.closest("[data-lva-edit]");
    if (ed) {
      const p = prov(ed.dataset.lvaEdit);
      A.openDialog(
        `<h2 id="adm-dialog-title">${esc(p.name)}</h2>${A.closeX()}<form class="dialog-form" novalidate>
        <div class="field"><label for="lva-e-name">Name</label><input id="lva-e-name" value="${esc(p.name)}"></div>
        ${p.limitKnown ? `<p class="hint">Its limit, ${p.limit}, comes from the ${p.kind === "hdhomerun" ? "tuner" : "account"} and follows it.</p>` : `<div class="row lva-row">${stepper("lva-e-limit", "Connections at once", p.limit, 1, 20, "This playlist doesn’t say how many: use what the subscription allows.")}</div>`}
        <div class="row lva-row">${stepper("lva-e-reserve", "Kept for this home", p.reserve, 0, Math.max(0, p.limit - 1), "Paired servers never take these, even when they’re free. Default 1 when there’s more than one.")}</div>
        ${p.kind !== "hdhomerun" ? `<div class="field"><label for="lva-e-sched">Refresh channels</label><div class="control"><select id="lva-e-sched"><option>Every day, at 4:00 AM</option><option>Every 12 hours</option><option>Every week</option></select>${svg("down", "chev")}</div></div>` : ""}
        <div class="dialog-foot"><button type="button" class="btn quiet danger" data-lva-remove="${p.id}">Remove…</button><span class="lv-grow"></span><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary" data-close>Save</button></div></form>`,
        false,
      );
      A.editing();
      A.dialogEl().querySelector("#lva-e-name").focus();
      return;
    }
    const rm = t.closest("[data-lva-remove]");
    if (rm) {
      const p = prov(rm.dataset.lvaRemove);
      A.closeDialog();
      A.askFirst({
        title: `Remove ${esc(p.name)}?`,
        body: `<p>Its ${p.feeds.toLocaleString("en-US")} feeds leave their channels; channels that had only its feeds go, with their favorites. Recordings already made stay in your libraries; ones still to come that need it are missed.</p>`,
        confirm: `Remove ${esc(p.name)}`,
        onConfirm: () => {
          T.providers = T.providers.filter((x) => x !== p);
          if (p.id === "globe") {
            L.S.big = "off";
            L.S.group = "all";
          }
          const left = new Set(lineup().map((c) => c.id));
          for (const id of [...T.selected]) if (!left.has(id)) T.selected.delete(id);
          T.gPicked?.clear();
          T.flash = `Removed ${esc(p.name)}.`;
          route();
        },
      });
      return;
    }
    const st = t.closest("[data-lva-step]");
    if (st && st.getAttribute("aria-disabled") !== "true") {
      const input = document.getElementById(st.dataset.lvaStep);
      input.value = Math.max(
        Number(input.min),
        Math.min(Number(input.max), Number(input.value) + Number(st.dataset.by)),
      );
      input.dispatchEvent(new Event("change", { bubbles: true }));
      return;
    }
    if (t.closest("[data-lva-addguide]")) return addGuideDialog();
    if (t.closest("[data-lva-xmltv]")) {
      A.openDialog(
        `<h2 id="adm-dialog-title">Add an XMLTV guide</h2>${A.closeX()}<form class="dialog-form" novalidate>
        <fieldset class="seg"><legend>The guide</legend><div class="seg-track"><label><input type="radio" name="lva-x-src" checked><span>An address</span></label><label><input type="radio" name="lva-x-src"><span>A file</span></label></div></fieldset>
        <div class="field"><label for="lva-x-url">Guide address</label><input id="lva-x-url" class="mono" placeholder="https://example.net/guide.xml.gz" spellcheck="false" aria-describedby="lva-x-h"><p class="hint" id="lva-x-h">Gzipped or plain, up to 512 MB unpacked. Kept as a secret, since it can hold a password.</p></div>
        <div class="field"><label for="lva-x-every">Fetch it</label><div class="control"><select id="lva-x-every"><option>Every day, at 4:20 AM</option><option>Every 12 hours</option></select>${svg("down", "chev")}</div></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary" data-close>Add the guide</button></div></form>`,
        false,
      );
      A.editing();
      A.dialogEl().querySelector("#lva-x-url").focus();
      return;
    }
    const fetchBtn = t.closest("[data-lva-fetch]");
    if (fetchBtn) {
      A.say("Fetching the guide. It runs as Live work in the background.");
      fetchBtn.innerHTML = `${svg("busy", "spin")}Fetching…`;
      fetchBtn.setAttribute("aria-disabled", "true");
      return;
    }
    const add = t.closest("[data-lva-sd-add]");
    if (add && add.getAttribute("aria-disabled") !== "true") {
      T.sd.lineups.push(add.dataset.lvaSdAdd);
      redraw("#lva-sd-mine");
      A.say("Lineup added to your Schedules Direct account.");
      return;
    }
    const drop = t.closest("[data-lva-sd-drop]");
    if (drop) {
      T.sd.lineups = T.sd.lineups.filter((x) => x !== drop.dataset.lvaSdDrop);
      redraw("#lva-sd-mine");
      return;
    }
    if (t.closest("[data-lva-sd-done]")) {
      T.flash = "Saved. Fetching 7 days of Schedules Direct’s guide for 38 channels; it takes a minute or two.";
      location.hash = "#settings/live-tv/guides";
      return;
    }
    if (t.closest("[data-lva-addtest]")) {
      T.add.testing = true;
      T.add.tested = "";
      redraw("[data-lva-addtest]");
      return A.later(() => {
        T.add.testing = false;
        const k = view.querySelector("[name=lva-kind]:checked")?.value;
        T.add.tested = T.add.big
          ? "Signed in. Active until June 1, 2027 · 4 connections · 25,312 channels in 2,048 groups from 80 regions. That’s a large lineup, so next you choose what to bring in."
          : k === "hdhomerun"
            ? "The tuner answered: 2 tuners, 82 channels from cable."
            : k === "m3u"
              ? "Read the playlist: 212 feeds in 9 groups. It names an XMLTV guide, which is added with it."
              : "Signed in. Active until March 3, 2027 · 2 connections · 1,284 channels in 41 groups.";
        redraw("[data-lva-addtest]");
        A.say(T.add.tested);
      }, 1100);
    }
    const op = t.closest("[data-lva-open]");
    if (op) {
      T.open[op.dataset.lvaOpen] = !T.open[op.dataset.lvaOpen];
      redraw(`[data-lva-open="${op.dataset.lvaOpen}"]`);
      return;
    }
    const che = t.closest("[data-lva-chedit]");
    if (che) return editChannelDialog(che.dataset.lvaChedit);
    const sp = t.closest("[data-lva-split]");
    if (sp) return splitDialog(sp.dataset.lvaSplit, Number(sp.dataset.feed));
    const ds = t.closest("[data-lva-dosplit]");
    if (ds) {
      e.preventDefault();
      A.closeDialog();
      T.flash =
        "Split off into a channel of its own, kept apart for good. Choose its group and guide channel with Edit.";
      redraw(".flash");
      return;
    }
    const pg = t.closest("[data-lva-page]");
    if (pg && pg.getAttribute("aria-disabled") !== "true") {
      T.page = Number(pg.dataset.lvaPage);
      redraw();
      view.querySelector(".lva-countrow")?.scrollIntoView({ block: "start" });
      view.querySelector('.lva-pager [aria-current="page"]')?.focus({ preventScroll: true });
      A.say(`Page ${T.page}.`);
      return;
    }
    if (t.closest("[data-lva-pickall]")) {
      T.selAll = { count: matching().length, except: new Set() };
      T.selected.clear();
      redraw("[data-lva-unpick]");
      A.say(`All ${num(T.selAll.count)} matching chosen.`);
      return;
    }
    const mergeBtn = t.closest("[data-lva-merge]");
    if (mergeBtn && mergeBtn.getAttribute("aria-disabled") !== "true" && chosenCount() > 1 && chosenCount() <= 10) {
      if (T.selAll) {
        T.selected = new Set(chosenIds());
        T.selAll = null;
      }
      return mergeDialog();
    }
    const hs = t.closest("[data-lva-hide], [data-lva-show]");
    if (hs) {
      const hide = hs.matches("[data-lva-hide]"),
        ids = chosenIds();
      ids.forEach((id) => T.bigHidden.set(id, hide));
      T.flash = hide
        ? `Hid ${many(ids.length, "channel")}. Nobody watches them now.`
        : `Showed ${many(ids.length, "channel")}. Everyone allowed their groups sees them now.`;
      T.selected.clear();
      T.selAll = null;
      redraw(".flash");
      return;
    }
    if (t.closest("[data-lva-domerge]")) {
      e.preventDefault();
      A.closeDialog();
      T.flash = `Merged ${T.selected.size} channels into one.`;
      T.selected.clear();
      redraw(".flash");
      return;
    }
    if (t.closest("[data-lva-unpick]")) {
      T.selected.clear();
      T.selAll = null;
      redraw();
      return;
    }
    if (t.closest("[data-lva-reset]")) {
      T.filter = { provider: "all", region: "all", group: "all", state: "all", find: "" };
      T.page = 1;
      T.selAll = null;
      redraw();
      return;
    }
    const chs = t.closest("[data-lva-chsave]");
    if (chs) {
      e.preventDefault();
      A.closeDialog();
      T.flash = "Saved. Your changes stay through refreshes.";
      redraw(".flash");
      return;
    }
    const gm = t.closest("[data-lva-gmove]");
    if (gm && gm.getAttribute("aria-disabled") !== "true") {
      const o = [...(T.groupOrder || ALL_GROUPS)];
      const i = o.indexOf(gm.dataset.lvaGmove),
        j = i + Number(gm.dataset.by);
      [o[i], o[j]] = [o[j], o[i]];
      T.groupOrder = o;
      redraw(`[data-lva-gmove="${CSS.escape(gm.dataset.lvaGmove)}"][data-by="${gm.dataset.by}"]`);
      A.say(`Moved ${gm.dataset.lvaGmove}. Saved.`);
      return;
    }
    if (t.closest("[data-lva-gorder-reset]")) {
      T.groupOrder = null;
      redraw("#lva-g-help");
      A.say("Back to the providers’ order.");
      return;
    }
    const rn = t.closest("[data-lva-rename]");
    if (rn) {
      const g = rn.dataset.lvaRename;
      A.openDialog(
        `<h2 id="adm-dialog-title">Rename ${esc(g)}</h2>${A.closeX()}<form class="dialog-form" novalidate><div class="field"><label for="lva-g-name">Name</label><input id="lva-g-name" value="${esc(g)}"><p class="hint">It keeps its place. The provider’s own name stays matched to it through refreshes.</p></div><div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary" data-close>Rename</button></div></form>`,
        false,
      );
      A.editing();
      A.dialogEl().querySelector("#lva-g-name").select();
      return;
    }
    if (t.closest("[data-lva-gmerge]") && (T.gPicked?.size || 0) > 1) {
      const list = [...T.gPicked];
      A.openDialog(
        `<h2 id="adm-dialog-title">Merge ${list.length} groups?</h2>${A.closeX()}<form class="dialog-form" novalidate><div class="dialog-lede"><p>Their channels become one group’s, in the place of ${esc(list[0])}, the first of them. Profiles limited to any of them see the merged group.</p></div><div class="field"><label for="lva-gm-name">Name</label><input id="lva-gm-name" value="${esc(list[0])}"></div><div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary" data-lva-gdomerge>Merge</button></div></form>`,
        false,
      );
      A.dialogEl().querySelector("#lva-gm-name").focus();
      return;
    }
    if (t.closest("[data-lva-gdomerge]")) {
      e.preventDefault();
      A.closeDialog();
      T.flash = `Merged ${T.gPicked.size} groups.`;
      T.gPicked.clear();
      redraw(".flash");
      return;
    }
    if (t.closest("[data-lva-gunpick]")) {
      T.gPicked?.clear();
      redraw();
      return;
    }
  });
  document.addEventListener("change", (e) => {
    if (!location.hash.startsWith("#settings/live-tv")) return;
    const t = e.target;
    if (t.dataset.lvcRegion && T.choose) {
      const gs = byRegion.get(rCode(t.dataset.lvcRegion)) || [];
      gs.forEach((g) => (t.checked ? T.choose.sel.add(g.name) : T.choose.sel.delete(g.name)));
      redraw(`[data-lvc-region="${t.dataset.lvcRegion}"]`);
      A.say(
        `${rName(rCode(t.dataset.lvcRegion))}: ${t.checked ? `all ${many(gs.length, "group")} chosen` : "none chosen"}.`,
      );
      return;
    }
    if (t.dataset.lvcGsw) {
      const g = t.dataset.lvcGsw;
      explicit();
      t.checked ? B.shown.add(g) : (B.shown.delete(g), B.picks.includes(g) && B.picks.splice(B.picks.indexOf(g), 1));
      L.clearPrograms?.();
      redraw(`[data-lvc-gsw="${CSS.escape(g)}"]`);
      A.say(`${g} ${t.checked ? "shown" : "hidden, and kept"}. Saved.`);
      return;
    }
    if (t.name === "lvc-gstate") {
      T.gUI.state = t.value;
      redraw(`[name=lvc-gstate][value=${t.value}]`);
      return;
    }
    if (t.dataset.lvcGroup && T.choose) {
      t.checked ? T.choose.sel.add(t.dataset.lvcGroup) : T.choose.sel.delete(t.dataset.lvcGroup);
      redraw(`[data-lvc-group="${CSS.escape(t.dataset.lvcGroup)}"]`);
      return;
    }
    if (t.name === "lva-kind") {
      T.add = { kind: t.value, tested: "", found: false, big: false };
      history.replaceState(null, "", `#settings/live-tv/providers/new/${t.value}`);
      redraw(`[name=lva-kind][value=${t.value}]`);
      mount(location.hash.slice(1).split("/"));
      return;
    }
    if (t.dataset.lvaPick) {
      const id = t.dataset.lvaPick;
      if (T.selAll) t.checked ? T.selAll.except.delete(id) : T.selAll.except.add(id);
      else t.checked ? T.selected.add(id) : T.selected.delete(id);
      if (T.selAll && !chosenCount()) T.selAll = null;
      redraw(`[data-lva-pick="${t.dataset.lvaPick}"]`);
      return;
    }
    if (t.dataset.lvaGpick) {
      T.gPicked ||= new Set();
      t.checked ? T.gPicked.add(t.dataset.lvaGpick) : T.gPicked.delete(t.dataset.lvaGpick);
      redraw(`[data-lva-gpick="${CSS.escape(t.dataset.lvaGpick)}"]`);
      return;
    }
    if (t.dataset.lvaPickpage !== undefined) {
      const from = (T.page - 1) * PER_PAGE;
      matching()
        .slice(from, from + PER_PAGE)
        .forEach((c) =>
          T.selAll
            ? t.checked
              ? T.selAll.except.delete(c.id)
              : T.selAll.except.add(c.id)
            : t.checked
              ? T.selected.add(c.id)
              : T.selected.delete(c.id),
        );
      if (T.selAll && !chosenCount()) T.selAll = null;
      redraw("[data-lva-pickpage]");
      return;
    }
    if (t.dataset.lvaFilter) {
      T.filter[t.dataset.lvaFilter] = t.value;
      if (t.dataset.lvaFilter === "region") T.filter.group = "all";
      T.page = 1;
      T.selAll = null;
      redraw(`#${t.id}`);
      return;
    }
    if (t.name === "lva-state") {
      T.filter.state = t.value;
      T.page = 1;
      T.selAll = null;
      redraw(`[name=lva-state][value=${t.value}]`);
      return;
    }
    if (t.dataset.lvaGshow) {
      const g = t.dataset.lvaGshow;
      t.checked ? T.hiddenGroups.delete(g) : T.hiddenGroups.add(g);
      redraw(`[data-lva-gshow="${CSS.escape(g)}"]`);
      A.say(`${g} ${t.checked ? "shown" : "hidden: nobody watches its channels"}. Saved.`);
      return;
    }
    if (t.name === "lva-jf") {
      T.jellyfin = t.value;
      const m = document.getElementById("lva-saved-watch");
      if (m) m.hidden = false;
      A.say(
        t.value === "all"
          ? "Saved. Jellyfin apps list every channel a profile may watch."
          : "Saved. Jellyfin apps list only a profile’s Favorites and pinned groups.",
      );
      return;
    }
    if (t.id?.startsWith("lva-az-")) {
      T.sortAZ[t.id.slice(7)] = t.checked;
      A.say("Saved.");
      return;
    }
    if (t.id === "lva-buffer") {
      T.buffer = Number(t.value);
      redraw("#lva-buffer");
      const m = document.getElementById("lva-saved-watch");
      if (m) m.hidden = false;
      A.say(`Pause buffer: ${T.buffer} minutes. Saved.`);
      return;
    }
    if (t.id === "lva-days") {
      T.days = Number(t.value);
      redraw("#lva-days");
      const m = document.getElementById("lva-saved-days");
      if (m) m.hidden = false;
      A.say(`${T.days} days ahead. Saved.`);
      return;
    }
    if (t.dataset.lvaMatch) {
      T.sd.matched[t.dataset.lvaMatch] = t.value;
      redraw(`#${t.id}`);
      return;
    }
  });
  document.addEventListener("input", (e) => {
    const lvcFind = e.target.matches?.("[data-lvc-find]") ? "lvc" : e.target.matches?.("[data-lvc-gfind]") ? "gui" : "";
    if (lvcFind) {
      const pos = e.target.selectionStart;
      if (lvcFind === "lvc" && T.choose) T.choose.find = e.target.value;
      else T.gUI.find = e.target.value;
      route();
      setMixed();
      const f = view.querySelector(lvcFind === "lvc" ? "[data-lvc-find]" : "[data-lvc-gfind]");
      f?.focus();
      f?.setSelectionRange(pos, pos);
      return;
    }
    if (!e.target.matches?.("[data-lva-find]")) return;
    T.filter.find = e.target.value;
    T.page = 1;
    T.selAll = null;
    const pos = e.target.selectionStart;
    route();
    const f = view.querySelector("[data-lva-find]");
    f.focus();
    f.setSelectionRange(pos, pos);
  });
  document.addEventListener("submit", (e) => {
    if (e.target.id === "lva-sd-signin") {
      e.preventDefault();
      location.hash = "#settings/live-tv/guides/sd/lineups";
      A.say("Signed in to Schedules Direct.");
    }
    if (e.target.id === "lva-sd-search") {
      e.preventDefault();
      A.say("3 lineups found for 94110.");
    }
    if (e.target.id === "lva-add" && T.add.big) {
      e.preventDefault();
      if (!T.add.tested) {
        view.querySelector("[data-lva-addtest]")?.click();
        return;
      }
      T.choose = null;
      location.hash = "#settings/live-tv/providers/new/xtream/choose";
      return;
    }
    if (e.target.id === "lva-add") {
      e.preventDefault();
      T.flash = "Added. Reading its channels and guide now: they show in the guide in a minute or two.";
      location.hash = "#settings/live-tv";
    }
    if (e.target.id === "lva-folder-form") {
      e.preventDefault();
      const m = document.getElementById("lva-saved-watch");
      if (m) m.hidden = false;
      A.say("Saved.");
    }
  });

  const lvaMock = addMock(
    "Live TV settings (phase 3)",
    `
    <a href="#settings/live-tv">Providers</a>
    <a href="#settings/live-tv/providers/new/xtream">Add a provider: Xtream</a>
    <a href="#settings/live-tv/providers/new/hdhomerun">Add a provider: HDHomeRun discovery</a>
    <a href="#settings/live-tv/guides">Guides</a>
    <a href="#settings/live-tv/guides/sd">Schedules Direct: sign in</a>
    <a href="#settings/live-tv/guides/sd/lineups">Schedules Direct: lineups</a>
    <a href="#settings/live-tv/guides/sd/match">Schedules Direct: match stations</a>
    <a href="#settings/live-tv/channels">Channels (the lineup)</a>
    <a href="#settings/live-tv/groups">Groups</a>
    <a href="#settings/users/a/simon/kids/can-do">Kids’ limits: Live TV groups</a>
    <p class="mock-note">A large lineup: Globe IPTV, 25,312 channels in 2,048 groups from 80 regions. These turn it on.</p>
    <a href="#settings/live-tv/providers/new/xtream/large">Add a large Xtream lineup</a>
    <a href="#settings/live-tv/providers/new/xtream/choose">Its import: choose what to bring in</a>
    <a href="#settings/live-tv/providers/globe/choose" data-lva-big>Globe IPTV: choose groups</a>
    <a href="#settings/live-tv/channels" data-lva-big>The lineup at 25,000</a>
    <a href="#settings/live-tv/groups" data-lva-big>Groups at 2,048</a>
    <a href="#settings/users/a/priya/priya/can-do" data-lva-big data-lva-priya>Priya’s limits: groups from a large lineup</a>
    <label><input type="checkbox" id="mock-lva-lapsed"> Schedules Direct lapsed</label>
    <label><input type="checkbox" id="mock-lva-rules"> Recording rules wait from Plex</label>`,
  );
  lvaMock.querySelector("#mock-lva-rules").onchange = (e) => {
    T.rulesWait = e.target.checked;
    route();
  };
  lvaMock.querySelector("#mock-lva-lapsed").onchange = (e) => {
    T.sdLapsed = e.target.checked;
    L.S.guideOut = e.target.checked;
    L.clearPrograms();
    route();
  };
  // The large lineup's links turn it on first (the Live TV panel's control does too).
  lvaMock.addEventListener("click", (e) => {
    const a = e.target.closest("[data-lva-big]");
    if (!a) return;
    if (L.S.big === "off") {
      L.S.big = "chosen";
      L.S.group = "start";
      L.clearPrograms();
    }
    // Priya, limited to a few groups from it, as an example.
    if (a.dataset.lvaPriya !== undefined) {
      const p = window.boshHousehold?.profiles?.priya;
      if (p) {
        p.limits.live = true;
        p.limits.liveGroups = [
          "News",
          "US| News",
          "US| Sport",
          "US| Sport: Football",
          "US| Sport: Basketball",
          "US| Documentaries",
          "UK| News",
          "UK| Sport",
          "UK| Documentaries",
          "US| Local: Northeast",
          "US| Movies",
          "UK| Entertainment",
        ];
      }
    }
  });
})();
