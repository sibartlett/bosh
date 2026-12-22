// Places for addresses (DESIGN.md#places-for-addresses; specs/ops.md#places-for-addresses):
// the country an address outside the home is in, from a list kept on the
// server, wherever an address shows. Settings → Network turns it on, from
// DB-IP's free country list or a file the administrator supplies.
// Loaded after admin.js; account.js, users.js, logs.js and activity.js ask it.
// ?places=off|downloading|on|failed|stale|filenew|file|filebad picks the list's state.
(() => {
  const A = window.boshAdmin;
  const { svg } = A,
    esc = escapeText;
  A.P.away ||= "M12 20.5s-6.5-5.6-6.5-11a6.5 6.5 0 0 1 13 0c0 5.4-6.5 11-6.5 11z M12 7.5v.01 M12 9.5a2 2 0 1 0 0-4";

  const STATES = ["off", "downloading", "on", "failed", "stale", "filenew", "file", "filebad"];
  const asked = new URLSearchParams(location.search).get("places");
  const PL = {
    state: STATES.includes(asked) ? asked : "on",
    path: asked === "filenew" ? "" : "/volume1/docker/bosh/dbip-country-lite-2026-11.mmdb",
    saved: false,
  };

  // The sample addresses, as the list places them; 198.51.100.9 isn't in it.
  const LIST = {
    "81.2.69.142": "GB",
    "81.2.69.160": "GB",
    "203.0.113.42": "PT",
    "198.51.100.23": "US",
    "198.51.100.7": "IE",
  };
  // Countries are named in the person's language, by the browser.
  const regions = new Intl.DisplayNames([document.documentElement.lang || "en-US"], { type: "region" });
  // The server's own network, as it sees it (192.168.1.0/24 in the mock),
  // and this computer and link-local addresses, which count as home too.
  const isHome = (a) => /^(192\.168\.1\.|127\.|169\.254\.|::1$|fe80:)/i.test(a);
  const isPrivate = (a) =>
    /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.|f[cd])/i.test(a);
  const working = () => ["on", "stale", "file"].includes(PL.state);

  // Where an address is: its home network, a private network (Tailscale's
  // range named), a country, or plain "Away from home" when there's no list
  // or the list doesn't have it.
  function place(addr) {
    if (!addr || isHome(addr)) return { kind: "home", name: "Home network" };
    if (isPrivate(addr))
      return {
        kind: "private",
        name: /^100\./.test(addr) ? "Tailscale" : "Private network",
      };
    const code = working() ? LIST[addr] : null;
    return code ? { kind: "country", name: regions.of(code), code } : { kind: "away", name: "Away from home" };
  }
  // "Portugal · 203.0.113.42": the place first, the address after it, always.
  function line(addr, { home = "Home network", strong = false } = {}) {
    const p = place(addr);
    const name = esc(p.kind === "home" ? home : p.name);
    return `${strong && p.kind !== "home" ? `<strong>${name}</strong>` : name}${addr ? ` <span class="pl-addr">· <span class="mono">${esc(addr)}</span></span>` : ""}`;
  }
  // DB-IP's license asks for this link on every page that shows its places.
  const showsCountry = (addrs) => working() && addrs.some((a) => place(a).kind === "country");
  function credit(addrs) {
    return showsCountry(addrs)
      ? `<p class="place-credit">Places: <a href="https://db-ip.com" target="_blank" rel="noopener">IP Geolocation by DB-IP</a></p>`
      : "";
  }
  window.boshPlaces = { place, line, credit, state: () => PL.state };

  /* ---------- Settings → Network ---------- */

  function pill() {
    return {
      off: "",
      downloading: `<span class="pill">${svg("busy", "spin")}Downloading</span>`,
      on: '<span class="pill ok">Working</span>',
      file: '<span class="pill ok">Working</span>',
      failed: '<span class="pill bad">Not downloaded</span>',
      stale: '<span class="pill late">Out of date</span>',
      filenew: "",
      filebad: '<span class="pill bad">Can’t read the file</span>',
    }[PL.state];
  }
  const dbipCredit = `<p class="credit pl-credit"><span><a href="https://db-ip.com" target="_blank" rel="noopener">IP Geolocation by DB-IP</a>, under the CC BY 4.0 license. Each page that shows a place links to DB-IP too, as the license asks.</span></p>`;

  function status() {
    const s = PL.state;
    if (s === "downloading")
      return `<div class="pl-status" role="status"><p><strong>Downloading December’s list from db-ip.com…</strong> <span class="pl-got">3.1 of 8.0 MB</span></p><progress class="scan-bar" max="8" value="3.1" aria-label="Downloading the country list"></progress><p class="hint">Until it’s in, addresses show without a place.</p></div>`;
    if (s === "on")
      return `<dl class="facts"><div><dt>List</dt><dd>DB-IP’s free country list, December 2026</dd></div><div><dt>Updated</dt><dd>Dec 2, 2026</dd></div><div><dt>Next</dt><dd>In early January, when DB-IP publishes it</dd></div></dl>${dbipCredit}`;
    if (s === "failed")
      return `<div class="notice problem" role="status">${svg("alert")}<div><p><strong>Couldn’t download the list.</strong> db-ip.com didn’t answer. Bosh tries again at 4:00 PM; until then, addresses show without a place.</p><button type="button" class="btn secondary small" data-pl-retry>Try now</button></div></div>`;
    if (s === "stale")
      return `<div class="notice trouble" role="status">${svg("alert")}<div><p><strong>Couldn’t update since Oct 1.</strong> db-ip.com didn’t answer. Places still come from September’s list, so a few may be out of date.</p><button type="button" class="btn secondary small" data-pl-retry>Try now</button></div></div>
        <dl class="facts"><div><dt>List</dt><dd>DB-IP’s free country list, September 2026</dd></div><div><dt>Updated</dt><dd>Sep 2, 2026</dd></div></dl>${dbipCredit}`;
    if (s === "filenew" || s === "file" || s === "filebad") {
      const bad = s === "filebad",
        got = s === "file";
      return `<form id="pl-file" class="pl-file" novalidate><div class="field"><label for="pl-path">The list’s file, on this server</label><input id="pl-path" class="mono" value="${esc(PL.path)}" spellcheck="false" autocomplete="off" aria-describedby="${bad ? "pl-path-error" : "pl-path-hint"}"${bad ? ' aria-invalid="true"' : ""}>${bad ? `<p class="field-error" id="pl-path-error" role="alert">${svg("alert")}That file isn’t a country list Bosh can read. It reads .mmdb files, like DB-IP’s or MaxMind’s GeoLite2 Country.</p>` : `<p class="hint" id="pl-path-hint">Bosh reads it again when it changes, and downloads nothing.</p>`}</div><div class="row-actions"><button class="btn secondary">Use this file</button></div></form>
        ${!got ? "" : `<dl class="facts"><div><dt>List</dt><dd>DB-IP’s free country list, November 2026</dd></div><div><dt>Read</dt><dd>Nov 28, 2026</dd></div></dl>${dbipCredit}`}`;
    }
    return "";
  }

  function placesSection() {
    const on = PL.state !== "off",
      fromFile = ["filenew", "file", "filebad"].includes(PL.state);
    return `<section class="pb-section pl" aria-labelledby="pl-h">
      <div class="pb-head"><h2 id="pl-h">Places for addresses</h2>${pill()}<span class="saved-note" id="saved-pl"${PL.saved ? "" : " hidden"}>${svg("check")}Saved</span></div>
      <p class="area-sub">The country an address outside your home is in, shown beside it in Sessions, Quick Connect, Apps and devices, and Activity. Bosh looks each one up in a list on this server: no address is sent anywhere.</p>
      ${A.sw("pl-on", "Show places", on, on ? "" : "Off: addresses show alone. Turned on, Bosh downloads DB-IP’s free country list from db-ip.com, about 8 MB, and a new one each month.")}
      ${
        on
          ? `<fieldset class="seg pl-src"><legend>The list</legend><div class="seg-track"><label><input type="radio" name="pl-src" value="dbip"${fromFile ? "" : " checked"}><span>DB-IP’s, updated monthly</span></label><label><input type="radio" name="pl-src" value="file"${fromFile ? " checked" : ""}><span>A file on this server</span></label></div></fieldset>
        ${status()}`
          : `<button type="button" class="btn quiet pl-use-file" data-pl-use-file>Use a file on this server instead</button>`
      }
    </section>`;
  }

  // Casting is as the web client has it (specs/casting.md); only its switch and its notices are drawn here
  // (?casting=local, docker). Setup's Playback step has the same notices (signin.html).
  const castingNotice = () =>
    ({
      local: `<div class="notice problem">${svg("alert")}<div><p><strong>Devices can't reach Bosh.</strong> Bosh listens only on this computer, behind a reverse proxy, so a TV can't fetch what it plays. Start it listening on the network (<span class="mono">--listen 0.0.0.0:2674</span>, or your port) to cast.</p></div></div>`,
      docker: `<div class="notice trouble">${svg("clock")}<div><p><strong>Bosh runs in Docker without the host's network.</strong> Looking for devices doesn't reach past Docker's own network, and a TV can't fetch what it plays from Bosh's address there. Run the container with the host's network (<span class="mono">network_mode: host</span>) to cast.</p></div></div>`,
    })[new URLSearchParams(location.search).get("casting")] ?? "";
  // Reverse proxies (proxies.js) lead: they decide every address the page's other sections see.
  function page() {
    return `${A.areaHead("network")}
      ${window.boshProxies?.section() ?? ""}
      <section class="pb-section" aria-labelledby="cast-h">
        <div class="pb-head"><h2 id="cast-h">Casting</h2></div>
        ${A.sw("cast-on", "Cast to TVs on this network", true, "On: Bosh looks for Google Cast and AirPlay devices on your network, and lists them where people play.")}
        ${castingNotice()}
      </section>
      ${placesSection()}`;
  }

  function redraw(focus) {
    const sec = document.querySelector("section.pl");
    if (!sec) return;
    sec.outerHTML = placesSection();
    if (focus) document.querySelector(focus)?.focus();
  }
  let downloads = 0;
  function download() {
    PL.state = "downloading";
    redraw();
    const mine = ++downloads;
    A.later(() => {
      if (PL.state !== "downloading" || mine !== downloads) return;
      PL.state = "on";
      PL.saved = true;
      redraw();
      A.say("The country list is in. Places show beside addresses.");
    }, 2400);
  }
  function mount() {
    const body = document.querySelector(".settings-body");
    if (!body || body.dataset.plMounted) return;
    body.dataset.plMounted = "1";
    body.addEventListener("change", (e) => {
      const t = e.target;
      if (t.id === "pl-on") {
        PL.saved = true;
        if (t.checked) return download();
        PL.state = "off";
        redraw("#pl-on");
        return A.say("Places are off. Addresses show alone; the list is deleted.");
      }
      if (t.name === "pl-src") {
        if (t.value === "file") {
          PL.state = PL.path ? "file" : "filenew";
          return redraw("#pl-path");
        }
        return download();
      }
    });
    body.addEventListener("click", (e) => {
      if (e.target.closest("[data-pl-retry]")) return download();
      if (e.target.closest("[data-pl-use-file]")) {
        PL.state = "filenew";
        PL.path = "";
        redraw("#pl-path");
      }
    });
    body.addEventListener("submit", (e) => {
      if (e.target.id !== "pl-file") return;
      e.preventDefault();
      PL.path = document.getElementById("pl-path").value.trim();
      PL.state = /\.mmdb$/i.test(PL.path) ? "file" : "filebad";
      PL.saved = PL.state === "file";
      redraw(PL.state === "file" ? "#pl-h" : "#pl-path");
      if (PL.state === "file") A.say("Saved. Places come from that file.");
    });
  }
  window.boshAreas ||= {};
  window.boshAreas.network = { page, mount };

  const group = addMock(
    "Places for addresses (G1)",
    `
    <label>The list <select id="mock-places">${[
      ["off", "Off"],
      ["downloading", "Downloading"],
      ["on", "Working"],
      ["failed", "Couldn’t download"],
      ["stale", "Out of date"],
      ["filenew", "A file, not given yet"],
      ["file", "A file on this server"],
      ["filebad", "A file it can’t read"],
    ]
      .map(([v, t]) => `<option value="${v}"${v === PL.state ? " selected" : ""}>${t}</option>`)
      .join("")}</select></label>
    <a href="#settings/network">Settings → Network</a>
    <a href="?casting=local#settings/network">Casting, when Bosh listens only on its own computer</a>
    <a href="?casting=docker#settings/network">Casting, in Docker without the host’s network</a>
    <a href="#account/sessions">Account → Sessions</a>
    <a href="#account/apps">Account → Apps and devices</a>
    <a href="#account/quick-connect/731052/check">Quick Connect, from Portugal</a>
    <a href="#account/quick-connect/590317/check">Quick Connect, from a private network</a>
    <a href="#settings/users/a/simon">A user’s sessions (Settings → Users)</a>
    <a href="#activity">Activity: Now playing</a>
    <a href="#activity/dashboard">Activity: Sending now</a>`,
  );
  group.querySelector("#mock-places").onchange = (e) => {
    PL.state = e.target.value;
    PL.saved = false;
    if (PL.state === "file" && !PL.path) PL.path = "/volume1/docker/bosh/dbip-country-lite-2026-11.mmdb";
    route();
  };
})();
