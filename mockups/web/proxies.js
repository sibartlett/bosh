// Reverse proxies (DESIGN.md#reverse-proxies; specs/remote.md#named-proxies,
// specs/ops.md#configuration): Settings → Network's list of the proxies in
// front of Bosh, whose forwarded headers it believes. The owner edits it;
// other administrators read it; the config file, when it sets the list, wins.
// Loaded after places.js, whose Network page draws this section first.
// ?proxies=empty|list|adding|bad|catchall|wide|home|public|internet|suggest|file|filesuggest|env|flag|admin picks the scene.
(() => {
  const A = window.boshAdmin;
  const { svg } = A,
    esc = escapeText;
  A.P.proxy = "M3.5 7.5h6v9h-6z M14.5 7.5h6v9h-6z M9.5 12h5";

  const SCENES = [
    ["empty", "Empty"],
    ["list", "With entries"],
    ["adding", "Adding"],
    ["bad", "Not an address"],
    ["catchall", "A catch-all, refused"],
    ["wide", "A wide public network, refused"],
    ["home", "The whole home network, refused"],
    ["public", "An internet address, asked again"],
    ["internet", "An internet address, trusted"],
    ["suggest", "The suggestion"],
    ["file", "Set in bosh.toml"],
    ["filesuggest", "Set in bosh.toml, a proxy missing"],
    ["env", "Set by the environment"],
    ["flag", "Set by a flag"],
    ["admin", "Another administrator"],
  ];
  const asked = new URLSearchParams(location.search).get("proxies");
  const scene = SCENES.some((s) => s[0] === asked) ? asked : "list";

  // Each entry: [address or network, last request through it ("" for none yet),
  // and, for an address on the internet, who confirmed it and when].
  const SAMPLE = [
    ["127.0.0.1", "just now"],
    ["::1", ""],
    ["172.18.0.0/16", "3 minutes ago"],
  ];
  const typed = {
    adding: "192.168.1.2",
    bad: "caddy.local",
    catchall: "0.0.0.0/0",
    wide: "198.0.0.0/8",
    home: "192.168.1.0/24",
    public: "203.0.113.80",
  };
  const RP = {
    scene,
    list: ["empty", "suggest"].includes(scene)
      ? []
      : [
          ...SAMPLE.map((e) => [...e]),
          ...(scene === "internet" ? [["203.0.113.80", "1 minute ago", "Simon on Dec 9"]] : []),
        ],
    value: typed[scene] || "",
    error: "",
    saved: false,
    // Forwarded requests seen from an address not on the list (once a run, from nearby peers only).
    seen: scene === "suggest" ? "127.0.0.1" : ["filesuggest", "admin"].includes(scene) ? "192.168.1.2" : "",
    // How the server sees this browser's own request: [client, the named proxy it came through or ""].
    you: scene === "suggest" || scene === "empty" ? ["127.0.0.1", ""] : ["192.168.1.20", "127.0.0.1"],
  };
  // The source that sets the list, when the server's configuration does.
  const SOURCES = {
    file: 'Set in <span class="mono">bosh.toml</span>, as <span class="mono">trusted_proxies</span>.',
    filesuggest: 'Set in <span class="mono">bosh.toml</span>, as <span class="mono">trusted_proxies</span>.',
    env: 'Set by <span class="mono">BOSH_TRUSTED_PROXIES</span> in the server’s environment.',
    flag: 'Set by <span class="mono">--trusted-proxies</span> where Bosh is started.',
  };
  const fromConfig = () => SOURCES[RP.scene];
  // Where to add a missing proxy, when the configuration sets the list.
  const WHERE = {
    file: '<span class="mono">trusted_proxies</span> in <span class="mono">bosh.toml</span>',
    filesuggest: '<span class="mono">trusted_proxies</span> in <span class="mono">bosh.toml</span>',
    env: '<span class="mono">BOSH_TRUSTED_PROXIES</span>',
    flag: '<span class="mono">--trusted-proxies</span>',
  };
  const isOwner = () => RP.scene !== "admin" && window.boshUsers?.U.owner !== false;
  const canEdit = () => isOwner() && !fromConfig();

  /* ---------- Reading what's typed ---------- */

  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/;
  function parse(text) {
    const [addr, bits, extra] = text.split("/");
    if (extra !== undefined) return null;
    const m = addr.match(v4);
    if (m) {
      if (m.slice(1).some((o) => +o > 255)) return null;
      const prefix = bits === undefined ? 32 : +bits;
      if (!/^\d+$/.test(bits ?? "32") || prefix > 32) return null;
      return { v: 4, octets: m.slice(1).map(Number), prefix };
    }
    if (/^[0-9a-f:]+$/i.test(addr) && addr.includes(":") && (addr.match(/::/g) || []).length <= 1) {
      const prefix = bits === undefined ? 128 : +bits;
      if (!/^\d+$/.test(bits ?? "128") || prefix > 128) return null;
      return { v: 6, addr: addr.toLowerCase(), prefix };
    }
    return null;
  }
  const isPrivate4 = ([a, b]) =>
    a === 10 ||
    a === 127 ||
    (a === 192 && b === 168) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 100 && b >= 64 && b <= 127) ||
    (a === 169 && b === 254);
  const isPrivate6 = (s) => s === "::1" || /^f[cd]|^fe[89ab]/.test(s);
  const isPublic = (p) => (p.v === 4 ? !isPrivate4(p.octets) : !isPrivate6(p.addr));
  // The server's own network, as places.js has it: 192.168.1.0/24.
  const toInt = (o) => ((o[0] << 24) | (o[1] << 16) | (o[2] << 8) | o[3]) >>> 0;
  const HOME = toInt([192, 168, 1, 0]);
  const holdsHome = (p) =>
    p.v === 4 && p.prefix > 0 && p.prefix <= 24 && toInt(p.octets) >>> (32 - p.prefix) === HOME >>> (32 - p.prefix);
  const size = (p) => 2 ** ((p.v === 4 ? 32 : 128) - p.prefix);
  const count = (n) =>
    n >= 1e6 ? `about ${Math.round(n / 1e6).toLocaleString("en-US")} million` : n.toLocaleString("en-US");

  // What an entry is, said beside it.
  function kind(text) {
    const p = parse(text);
    if (!p) return "";
    const where =
      (p.v === 4 && p.octets[0] === 127) || text === "::1"
        ? "This computer"
        : p.v === 4 && p.octets[0] === 192 && p.octets[1] === 168 && p.octets[2] === 1
          ? "Home network"
          : p.v === 4 && p.octets[0] === 100 && p.octets[1] >= 64 && p.octets[1] <= 127
            ? "Tailscale"
            : isPublic(p)
              ? "On the internet"
              : "Private network";
    const net = p.prefix < (p.v === 4 ? 32 : 128);
    return net ? `${where}, ${count(size(p))} addresses` : where;
  }

  // Refused outright, with the reason; null when it can go on the list.
  function refusal(text, p) {
    if (!p) return "That isn’t an address or a network. Try one like 192.168.1.2 or 172.18.0.0/16.";
    if (p.prefix === 0)
      return `Bosh can’t trust every address: anyone could then say who they are. Add the proxy’s own address.`;
    if (isPublic(p) && p.prefix < (p.v === 4 ? 12 : 28))
      return `${esc(text)} covers ${count(size(p))} addresses on the internet, too many to all be your proxies. Add the proxy’s own address.`;
    if (holdsHome(p))
      return `${esc(text)} is your whole home network: everyone at home would count as a proxy and seem to be away. Add the proxy’s own address.`;
    if (RP.list.some((e) => e[0] === text)) return `${esc(text)} is already on the list.`;
    return null;
  }

  /* ---------- Drawing ---------- */

  function row([addr, last, confirmed], i) {
    const remove = canEdit()
      ? `<button type="button" class="btn quiet small" data-rp-remove="${i}" aria-label="Remove ${esc(addr)}">Remove</button>`
      : "";
    // An address on the internet keeps its warning after it's trusted.
    const what = confirmed
      ? `<span class="rp-internet">${svg("alert")}${esc(kind(addr))}, confirmed by ${esc(confirmed)}</span>`
      : esc(kind(addr));
    return `<li><div class="rp-what"><span class="mono rp-addr">${esc(addr)}</span><span class="rp-meta">${what} · ${last ? `Last request ${esc(last)}` : "No requests through it yet"}</span></div>${remove}</li>`;
  }

  // How the server sees this browser's own request: proof the list works.
  function you() {
    const [client, via] = RP.you;
    const where = (a) => `<span class="mono">${esc(a)}</span> (${kind(a).toLowerCase()})`;
    return `<p class="rp-you">You reach Bosh from ${where(client)}${via ? `, through ${where(via)}` : ""}.</p>`;
  }

  function suggestion() {
    if (!RP.seen || RP.list.some((e) => e[0] === RP.seen)) return "";
    const where = kind(RP.seen).toLowerCase();
    const ask = `<strong>Requests from <span class="mono">${esc(RP.seen)}</span> (${where}) look like they come through a proxy.</strong>`;
    // Another administrator is told who can act on it; the config file says where.
    if (fromConfig())
      return `<div class="notice rp-suggest">${svg("proxy")}<p>${ask} To trust it, add it to ${WHERE[RP.scene]}.</p></div>`;
    if (!isOwner())
      return `<div class="notice rp-suggest">${svg("proxy")}<p>${ask} Simon, the owner, can trust it here.</p></div>`;
    return `<div class="notice rp-suggest">${svg("proxy")}<div><p>${ask} Trust it?</p><button type="button" class="btn secondary small" data-rp-trust>Trust ${esc(RP.seen)}</button></div></div>`;
  }

  function form() {
    if (!canEdit()) return "";
    const err = RP.error;
    return `<form id="rp-form" class="rp-form" novalidate><div class="field"><label for="rp-new">Add an address or network</label>
      <div class="rp-add"><input id="rp-new" class="mono" value="${esc(RP.value)}" spellcheck="false" autocomplete="off" autocapitalize="none" inputmode="url" aria-describedby="${err ? "rp-new-error" : "rp-new-hint"}"${err ? ' aria-invalid="true"' : ""}><button class="btn secondary">Add</button></div>
      ${err ? `<p class="field-error" id="rp-new-error" role="alert">${svg("alert")}<span>${err}</span></p>` : `<p class="hint" id="rp-new-hint">The proxy’s address as Bosh sees it, or a network holding proxies alone, like a Docker network’s 172.18.0.0/16. Separate several with commas.</p>`}
    </div></form>`;
  }

  function section() {
    const list = RP.list.length
      ? `<ul class="rp-list" aria-label="Trusted proxies">${RP.list.map(row).join("")}</ul>`
      : `<p class="rp-none">None. Each request’s address is the one it arrives from.</p>`;
    const note = fromConfig()
      ? `<p class="rp-locked">${svg("lock")}<span>${fromConfig()}</span></p>`
      : !isOwner()
        ? `<p class="rp-locked">${svg("lock")}<span>Only Simon, the owner, changes these.</span></p>`
        : "";
    return `<section class="pb-section rp" aria-labelledby="rp-h">
      <div class="pb-head"><h2 id="rp-h">Reverse proxies</h2><span class="saved-note" id="saved-rp"${RP.saved ? "" : " hidden"}>${svg("check")}Saved</span></div>
      <p class="area-sub">Bosh sees each person’s own address through the proxies listed here, like Caddy, nginx, cloudflared or your NAS’s own, and through no others.</p>
      ${list}
      ${you()}
      ${suggestion()}
      ${note}
      ${form()}
    </section>`;
  }

  function redraw(focus) {
    const sec = document.querySelector("section.rp");
    if (!sec) return;
    sec.outerHTML = section();
    if (focus) document.querySelector(focus)?.focus();
  }

  /* ---------- Changing it ---------- */

  function add(entries, how, publics = []) {
    entries.forEach((e) => RP.list.push([e, "", publics.includes(e) ? "you just now" : undefined]));
    RP.value = "";
    RP.error = "";
    RP.saved = true;
    redraw(how === "trust" ? "#rp-h" : "#rp-new");
    A.say(
      `Trusted ${entries.join(", ")}. Requests through ${entries.length === 1 ? "it" : "them"} now show each person’s own address.`,
    );
  }

  function confirmPublic(entries, publics) {
    const one = publics.length === 1;
    const nets = publics.some((e) => e.includes("/")) ? "networks" : "addresses";
    A.askFirst({
      title: one
        ? `Trust ${esc(publics[0])}, ${publics[0].includes("/") ? "a network" : "an address"} on the internet?`
        : `Trust ${publics.length} ${nets} on the internet?`,
      body: `<p>Proxies are almost always on this computer or your home network. A proxy you trust can say who any request is from, so one that isn’t yours could pass anyone off as someone at home.</p><p>Trust ${one ? "it" : "them"} only if you run a proxy there, like a server you rent or a service in front of Bosh.</p>`,
      confirm: one ? `Trust ${esc(publics[0])}` : `Trust ${publics.length} ${nets}`,
      danger: false,
      onConfirm: () => add(entries, "", publics),
    });
  }

  function submit(text) {
    RP.value = text;
    const entries = text
      .split(/[\s,]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    if (!entries.length) {
      RP.error = "Type an address or a network.";
      return redraw("#rp-new");
    }
    for (const e of entries) {
      const why = refusal(e, parse(e));
      if (why) {
        RP.error = entries.length > 1 && !why.includes(esc(e)) ? `${esc(e)}: ${why}` : why;
        return redraw("#rp-new");
      }
    }
    RP.error = "";
    const publics = entries.filter((e) => isPublic(parse(e)));
    if (publics.length) return confirmPublic(entries, publics);
    add(entries);
  }

  function mount() {
    const body = document.querySelector(".settings-body");
    if (!body || body.dataset.rpMounted) return;
    body.dataset.rpMounted = "1";
    body.addEventListener("submit", (e) => {
      if (e.target.id !== "rp-form") return;
      e.preventDefault();
      submit(document.getElementById("rp-new").value.trim());
    });
    body.addEventListener("input", (e) => {
      if (e.target.id === "rp-new") RP.value = e.target.value;
    });
    body.addEventListener("click", (e) => {
      const rm = e.target.closest("[data-rp-remove]");
      if (rm) {
        const i = +rm.dataset.rpRemove;
        const [addr, last] = RP.list[i];
        const remove = () => {
          RP.list.splice(i, 1);
          RP.saved = true;
          redraw("#rp-new");
          A.say(`Removed ${addr}. Requests through it now show its own address.`);
        };
        // A proxy still in use asks first: everyone behind it would seem to be on its computer.
        if (!last) return remove();
        return A.askFirst({
          title: `Stop trusting ${esc(addr)}?`,
          body: `<p>Requests came through it ${esc(last)}. Without it, everyone who reaches Bosh through it seems to be at ${esc(addr)} (${esc(kind(addr).toLowerCase())}).</p>`,
          confirm: `Stop trusting ${esc(addr)}`,
          onConfirm: remove,
        });
      }
      if (e.target.closest("[data-rp-trust]")) add([RP.seen], "trust");
    });
    // The scenes that open with what was typed already sent.
    if (["bad", "catchall", "wide", "home", "public"].includes(RP.scene) && !RP.opened) {
      RP.opened = true;
      submit(RP.value);
    }
    if (RP.scene === "adding" && !RP.opened) {
      RP.opened = true;
      document.getElementById("rp-new")?.focus();
    }
  }

  // places.js draws the Network page, with this section first.
  const network = window.boshAreas.network;
  window.boshAreas.network = {
    ...network,
    mount: (parts) => {
      network.mount(parts);
      mount();
    },
  };

  // The administrator's indicator, for the owner alone: what's wrong is
  // everyone seeming to be on the proxy's computer, and only the owner can fix it.
  window.boshProxies = {
    section,
    attention: () =>
      RP.seen && isOwner() && !RP.list.some((e) => e[0] === RP.seen)
        ? [
            {
              kind: "trouble",
              icon: "proxy",
              text: "Requests come through a proxy Bosh doesn’t trust",
              sub: `From ${RP.seen}, so everyone seems to be on that computer`,
              href: "#settings/network",
            },
          ]
        : [],
  };

  const group = addMock(
    "Reverse proxies (RP3)",
    `<label>Scene <select id="mock-proxies">${SCENES.map(
      ([v, t]) => `<option value="${v}"${v === RP.scene ? " selected" : ""}>${t}</option>`,
    ).join("")}</select></label>
    <a href="#settings/network">Settings → Network</a>
    <a href="#settings/logs">Logs: a change to the list</a>`,
  );
  group.querySelector("#mock-proxies").onchange = (e) => {
    const s = e.target.value;
    const u = new URL(location.href);
    u.searchParams.set("proxies", s);
    u.hash = "#settings/network";
    location.href = u.href;
  };
})();
