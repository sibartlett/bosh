// Reverse proxies (DESIGN.md#reverse-proxies; specs/remote.md#named-proxies,
// specs/ops.md#configuration): Settings → Network's list of the proxies in
// front of Bosh, whose forwarded headers it believes. The owner edits it;
// other administrators read it; the config file, when it sets the list, wins.
// Loaded after places.js, whose Network page draws this section first.
// ?proxies=empty|list|adding|bad|catchall|wide|home|public|internet|suggest|docker|file|filesuggest|env|flag|admin|silent picks the scene.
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
    ["docker", "The suggestion, Docker’s gateway"],
    ["file", "Set in bosh.toml"],
    ["filesuggest", "Set in bosh.toml, a proxy missing"],
    ["env", "Set by the environment"],
    ["flag", "Set by a flag"],
    ["admin", "Another administrator"],
    ["silent", "Removing one that says nothing"],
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
  // A container's own default gateway: other connections can arrive from it as well as a proxy's.
  const GATEWAY = "172.18.0.1";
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
    list: ["empty", "suggest", "docker"].includes(scene)
      ? []
      : [
          ...SAMPLE.map((e) => [...e]),
          ...(scene === "internet" ? [["203.0.113.80", "1 minute ago", "Simon on Dec 9"]] : []),
        ],
    value: typed[scene] || "",
    error: "",
    saved: false,
    // Forwarded requests seen from an address not on the list (in the last day, from nearby peers only).
    seen: { suggest: "127.0.0.1", docker: GATEWAY, filesuggest: "192.168.1.2", admin: "192.168.1.2" }[scene] || "",
    // This browser's own request: it reaches Bosh through the proxy at 127.0.0.1, which
    // forwards 192.168.1.20; the server believes that only while 127.0.0.1 is on the list.
    // With nothing on the list, the empty scene's browser comes directly.
    you: ["empty", "docker", "silent"].includes(scene)
      ? { peer: "192.168.1.20", forwarded: "" }
      : { peer: "127.0.0.1", forwarded: "192.168.1.20" },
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
  // On the list, alone or in a network.
  const listed = (addr) => RP.list.some((e) => inside(parse(addr), parse(e[0])));
  // The proxy this browser came through while it isn't trusted, and that or the one seen lately.
  const yours = () => (RP.you.forwarded && !listed(RP.you.peer) ? RP.you.peer : "");
  const noticed = () => yours() || (RP.seen && !listed(RP.seen) ? RP.seen : "");

  /* ---------- Reading what's typed ---------- */

  // An address or network as a number and a prefix: { v: 4 | 6, n: BigInt, prefix, bits }.
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/;
  function addr4(text) {
    const m = text.match(v4);
    if (!m || m.slice(1).some((o) => +o > 255)) return null;
    return m.slice(1).reduce((n, o) => (n << 8n) | BigInt(o), 0n);
  }
  function addr6(text) {
    if (!/^[0-9a-f:.]+$/i.test(text) || text.includes(":::")) return null;
    const halves = text.split("::");
    if (halves.length > 2) return null;
    const groups = (h) => (h === "" ? [] : h.split(":"));
    const [head, tail = null] = halves.map(groups);
    const all = [...head, ...(tail || [])];
    // An IPv4 tail (::ffff:192.0.2.1) counts as two groups.
    const last = all.at(-1);
    let four = null;
    if (last?.includes(".")) {
      four = addr4(last);
      if (four === null) return null;
      all.pop();
      (tail || head).pop();
    }
    if (all.some((g) => !/^[0-9a-f]{1,4}$/i.test(g))) return null;
    const count = all.length + (four === null ? 0 : 2);
    if (tail === null ? count !== 8 : count > 7) return null;
    const fill = Array(8 - count).fill("0");
    const parts = [...head, ...(tail === null ? [] : fill), ...(tail || [])];
    let n = parts.reduce((n, g) => (n << 16n) | BigInt(parseInt(g, 16)), 0n);
    if (four !== null) n = (n << 32n) | four;
    return n;
  }
  function parse(text) {
    const [addr, bits, extra] = text.split("/");
    if (extra !== undefined || (bits !== undefined && !/^\d{1,3}$/.test(bits))) return null;
    const n4 = addr4(addr);
    const v = n4 !== null ? 4 : addr.includes(":") ? 6 : 0;
    const n = v === 4 ? n4 : v === 6 ? addr6(addr) : null;
    if (n === null) return null;
    const width = v === 4 ? 32 : 128;
    const prefix = bits === undefined ? width : +bits;
    if (prefix > width) return null;
    return { v, n, prefix, width };
  }
  const net = (text) => {
    const [a, len] = text.split("/");
    return { ...parse(a), prefix: +len };
  };
  // Whether all of p lies inside block.
  const inside = (p, block) =>
    p.v === block.v &&
    p.prefix >= block.prefix &&
    p.n >> BigInt(p.width - block.prefix) === block.n >> BigInt(p.width - block.prefix);
  // The same address or network, however it was written.
  const key = (p) => `${p.v}:${p.n >> BigInt(p.width - p.prefix)}/${p.prefix}`;
  const LOOPBACK = ["127.0.0.0/8", "::1/128"].map(net);
  const HOME = net("192.168.1.0/24");
  const TAILSCALE = net("100.64.0.0/10");
  const PRIVATE = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16", "fc00::/7", "fe80::/10"].map(net);
  // Public unless the whole range sits inside one private block.
  const isPublic = (p) => ![...LOOPBACK, HOME, TAILSCALE, ...PRIVATE].some((b) => inside(p, b));
  // The server's own network, as places.js has it, inside what was typed.
  const holdsHome = (p) => p.prefix > 0 && inside(HOME, p);
  const size = (p) => {
    const n = 2 ** (p.width - p.prefix);
    if (p.v === 6) return `a /${p.prefix}`;
    return `${n >= 1e6 ? `about ${Math.round(n / 1e6).toLocaleString("en-US")} million` : n.toLocaleString("en-US")} addresses`;
  };

  // What an entry is, said beside it.
  function kind(text) {
    const p = parse(text);
    if (!p) return "";
    const where = LOOPBACK.some((b) => inside(p, b))
      ? "This computer"
      : inside(p, HOME)
        ? "Home network"
        : inside(p, TAILSCALE)
          ? "Tailscale"
          : isPublic(p)
            ? "On the internet"
            : "Private network";
    return p.prefix < p.width ? `${where}, ${size(p)}` : where;
  }

  // Refused outright, with the reason; null when it can go on the list.
  function refusal(text, p) {
    if (!p) return "That isn’t an address or a network. Try one like 192.168.1.2 or 172.18.0.0/16.";
    if (p.prefix === 0)
      return `Bosh can’t trust every address: anyone could then say who they are. Add the proxy’s own address.`;
    if (isPublic(p) && p.prefix < (p.v === 4 ? 12 : 28))
      return `${esc(text)} covers ${p.v === 4 ? size(p) : "a vast share of the addresses"} on the internet, too many to all be your proxies. Add the proxy’s own address.`;
    if (holdsHome(p))
      return `${esc(text)} is your whole home network: everyone at home would count as a proxy and seem to be away. Add the proxy’s own address.`;
    if (RP.list.some((e) => key(parse(e[0])) === key(p))) return `${esc(text)} is already on the list.`;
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
    const { peer, forwarded } = RP.you;
    const trusted = listed(peer);
    const [client, via] = trusted ? [forwarded, peer] : [peer, ""];
    const where = (a) => `<span class="mono">${esc(a)}</span> (${kind(a).toLowerCase()})`;
    // Through a nearby proxy that isn't on the list (it sent forwarded headers), the request counts as away.
    if (!trusted && forwarded)
      return `<p class="rp-you">You reach Bosh through ${where(peer)}, a proxy Bosh doesn’t trust, so you count as away.</p>`;
    return `<p class="rp-you">You reach Bosh from ${where(client)}${via ? `, through ${where(via)}` : ""}.</p>`;
  }

  function suggestion() {
    const ip = noticed();
    if (!ip) return "";
    const where = kind(ip).toLowerCase();
    const ask = `<strong>Requests from <span class="mono">${esc(ip)}</span> (${where}) look like they come through a proxy.</strong>`;
    const notice = (more) => `<div class="notice rp-suggest">${svg("proxy")}<div><p>${ask}</p>${more}</div></div>`;
    // Another administrator is told who can act on it; the config file says where.
    if (!fromConfig() && !isOwner()) return notice("<p>Simon, the owner, can trust it here.</p>");
    const about = window.boshAddress.aboutTrusting(ip);
    if (fromConfig()) return notice(`${about}<p>To trust it, add it to ${WHERE[RP.scene]}. Then restart Bosh.</p>`);
    // Docker's gateway can stand for other connections too, so one press doesn't trust it.
    if (ip === GATEWAY) return notice(about);
    return notice(`${about}<button type="button" class="btn secondary small" data-rp-trust>Trust ${esc(ip)}</button>`);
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
      <div class="pb-head"><h2 id="rp-h" tabindex="-1">Reverse proxies</h2><span class="saved-note" id="saved-rp"${RP.saved ? "" : " hidden"}>${svg("check")}Saved</span></div>
      <p class="area-sub">Bosh sees each person’s own address through the proxies listed here, and through no others.</p>
      ${list}
      ${you()}
      ${suggestion()}
      ${note}
      ${form()}
    </section>`;
  }

  function redraw(focus) {
    window.boshNotifications?.paint();
    const sec = document.querySelector("section.rp");
    if (!sec) return;
    sec.outerHTML = section();
    // The address's summary, above it, goes by the same list.
    const sum = document.querySelector("section.ad-sum");
    if (sum) sum.outerHTML = window.boshAddress.summary();
    if (focus) document.querySelector(focus)?.focus();
  }

  /* ---------- Changing it ---------- */

  // then: what trusting it leads to on the Address page, which says so itself.
  function add(entries, how, publics = [], then) {
    entries.forEach((e) => RP.list.push([e, "", publics.includes(e) ? "you just now" : undefined]));
    RP.value = "";
    RP.error = "";
    RP.saved = !then;
    if (then) {
      window.boshNotifications?.paint();
      return then();
    }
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
    const keys = new Set();
    for (const e of entries) {
      const p = parse(e);
      const twice = p && keys.has(key(p));
      if (p) keys.add(key(p));
      const why = twice ? `${esc(e)} is in what you typed twice.` : refusal(e, p);
      if (why) {
        RP.error = entries.length > 1 && !why.includes(esc(e)) ? `${esc(e)}: ${why}` : why;
        return redraw("#rp-new");
      }
    }
    const publics = entries.filter((e) => isPublic(parse(e)));
    if (publics.length) {
      // An error from an earlier try goes before the question.
      if (RP.error) {
        RP.error = "";
        redraw();
      }
      return confirmPublic(entries, publics);
    }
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
          body: `<p>Requests came through it ${esc(last)}. Without it, everyone who reaches Bosh through it seems to be at ${esc(addr)} (${esc(kind(addr).toLowerCase())}).</p>${
            // This one says nothing of where people are.
            RP.scene === "silent" && addr === "127.0.0.1"
              ? "<p>It doesn’t say where people are, so everyone through it then counts as home, even when they’re away.</p>"
              : ""
          }`,
          confirm: `Stop trusting ${esc(addr)}`,
          onConfirm: remove,
        });
      }
      if (e.target.closest("[data-rp-trust]")) add([noticed()], "trust");
    });
    // The scenes that open with what was typed already sent.
    if (["bad", "catchall", "wide", "home", "public"].includes(RP.scene) && !RP.opened) {
      RP.opened = true;
      submit(RP.value);
    }
    if (RP.scene === "silent" && !RP.opened) {
      RP.opened = true;
      document.querySelector("[data-rp-remove]")?.click();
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

  // Also for Bosh's address (address.js), whose checks offer the same trust.
  window.boshProxies = {
    section,
    listed,
    yours,
    noticed,
    place: (addr) => kind(addr).toLowerCase(),
    isGateway: (addr) => addr === GATEWAY,
    onInternet: (addr) => isPublic(parse(addr)),
    // Who can trust one: this person, or where the server's configuration sets the list.
    canEdit,
    where: () => WHERE[RP.scene],
    trust: (addr, then) => add([addr], "trust", [], then),
    // What the Address page's scene needs here, unless ?proxies= picks one.
    follow: (state) => {
      if (!asked) Object.assign(RP, state);
    },
    // Needs attention, for the owner alone: what's wrong is everyone through the proxy
    // counting as away (decided 2026-12-20, N3), and only the owner can fix it.
    attention: () =>
      noticed() && isOwner()
        ? [
            {
              kind: "trouble",
              icon: "proxy",
              text: "Requests come through a proxy Bosh doesn’t trust",
              sub: `From ${noticed()}, so everyone through it counts as away`,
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
