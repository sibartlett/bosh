// Bosh's address (DESIGN.md#bosh-s-address; specs/remote.md): Settings → Network → Address,
// the one HTTPS address the household uses at home and away, how it's reached, and the two
// checks: from away (a phone on mobile data, by a QR code; away-check.html is the phone's
// page) and from home (that devices at home reach the server directly, not out to the
// internet and back). Network's own page leads with a summary of it.
// Loaded after places.js and proxies.js, whose Network page it wraps.
// ?address=<scene> picks the scene; the mock's "Bosh's address (SEC5)" group lists them.
(() => {
  const A = window.boshAdmin;
  const { svg } = A,
    esc = escapeText;
  A.P.globe =
    "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18 M3.5 9h17 M3.5 15h17 M12 3c2.6 2.6 3.6 5.6 3.6 9s-1 6.4-3.6 9 M12 3C9.4 5.6 8.4 8.6 8.4 12s1 6.4 3.6 9";
  A.P.phone = "M7.5 3h9v18h-9z M11 18h2";
  A.P.copy = "M8.5 8.5h11v11h-11z M15.5 8.5v-4h-11v11h4";
  A.P.cross = "M7 7l10 10M17 7 7 17";
  A.P.dot = "M12 11v2";

  const SCENES = [
    ["home", "Home only (the default)"],
    ["choose-proxy", "Setting up: a reverse proxy"],
    ["choose-tailscale", "Setting up: Tailscale, its name found"],
    ["saved", "Saved, not checked yet"],
    ["pass", "Both checks passed"],
    ["away-waiting", "From away: waiting for the phone"],
    ["away-running", "From away: the phone is checking"],
    ["away-noshow", "From away: no phone after 2 minutes"],
    ["away-dns", "From away: the name isn’t found"],
    ["away-elsewhere", "From away: the name leads elsewhere"],
    ["away-unreach", "From away: nothing answered"],
    ["away-cert", "From away: a certificate warning"],
    ["away-other", "From away: another server answered"],
    ["away-slow", "From away: too slow for 1080p"],
    ["away-home", "From away: taken for a device at home"],
    ["away-wifi", "From away: the phone was at home"],
    ["away-proxy-first", "From away: a proxy to trust, before any phone"],
    ["away-proxy-other", "From away: a proxy to trust, but the phone comes another way and passes"],
    ["away-proxy", "From away: the phone came through a proxy Bosh doesn’t trust"],
    ["away-proxy-trusted", "From away: that proxy trusted, the same code again"],
    ["away-proxy-old", "From away: an earlier pass that proves nothing"],
    ["away-proxy-another", "From away: one proxy trusted, the phone came through another"],
    ["away-proxy-internet", "From away: the proxy is on the internet"],
    ["away-proxy-docker", "From away: the proxy may be Docker’s gateway"],
    ["away-proxy-admin", "From away: a proxy to trust, for another administrator"],
    ["away-proxy-file", "From away: a proxy to trust, the list set in bosh.toml"],
    ["away-silent-old", "From away: an earlier pass, set aside for a trusted proxy that says nothing"],
    ["away-proxy-silent", "From away: a trusted proxy didn’t say where the phone is"],
    ["home-running", "From home: checking"],
    ["home-long", "From home: the long way, through the internet"],
    ["home-proxy", "From home: through a proxy Bosh doesn’t trust"],
    ["home-silent", "From home: a trusted proxy didn’t say where this browser is"],
    ["home-unreach", "From home: the name doesn’t work at home"],
    ["home-away", "From home: this browser is away"],
    ["funnel-long", "Funnel: a TV at home through Funnel’s relay"],
    ["lan", "HTTPS at home only"],
    ["lan-proxy", "HTTPS at home only: through a proxy Bosh doesn’t trust"],
    ["admin", "Another administrator (read-only)"],
    ["environment", "Set by the server’s environment"],
    ["environment-proxy", "Set by the server’s environment, as the trusted proxies are"],
  ];
  const asked = new URLSearchParams(location.search).get("address");
  const scene = SCENES.some((s) => s[0] === asked) ? asked : "pass";

  // The ways (specs/remote.md#the-ways). The away relay is under consideration, so it isn't offered.
  const WAYS = {
    home: ["Home only", "Nothing to set up. Away from home, nothing plays."],
    lan: [
      "HTTPS at home only",
      "Your own domain pointed at the server, for the app, downloads and passkeys. Away, nothing plays.",
    ],
    tailscale: ["Tailscale", "Private to your devices that run Tailscale, at home and away."],
    funnel: ["Tailscale Funnel", "A public address from Tailscale, for people without it. Funnel limits speed."],
    proxy: ["A reverse proxy with a domain", "Your own domain, and a port forward on your router."],
  };
  const GUIDES = {
    tailscale: "managing-your-server/away-from-home/#tailscale",
    funnel: "managing-your-server/away-from-home/#tailscale-funnel",
    lan: "managing-your-server/https/#with-your-own-domain",
    proxy: "managing-your-server/away-from-home/#your-own-domain",
  };
  const NAMES = {
    lan: "bosh.example.com",
    proxy: "bosh.example.com",
    tailscale: "bosh.tail4f2a9.ts.net",
    funnel: "bosh.tail4f2a9.ts.net",
  };
  const LAN = "http://192.168.1.10:2674"; // the address devices at home use without one
  const HOME_IP = "203.0.113.7"; // the home's public address, as Bosh's iroh endpoint finds it

  const wayOf = scene.startsWith("funnel")
    ? "funnel"
    : scene === "choose-tailscale"
      ? "tailscale"
      : scene.startsWith("lan")
        ? "lan"
        : "proxy";
  const set = !["home", "choose-proxy", "choose-tailscale"].includes(scene);
  // The scenes with a proxy in the way: its address, and what Reverse proxies then shows. direct: this
  // browser is on the home network, not behind the proxy.
  const PROXY = {
    "away-proxy-first": { seen: "127.0.0.1" },
    "away-proxy-other": { seen: "192.168.1.2", direct: true },
    "away-proxy": { seen: "127.0.0.1" },
    "away-proxy-trusted": { seen: "127.0.0.1", list: [["127.0.0.1", "just now"]] },
    "away-proxy-old": { seen: "127.0.0.1" },
    "away-proxy-another": { seen: "172.18.0.5", list: [["127.0.0.1", "just now"]] },
    "away-proxy-internet": { seen: "203.0.113.80" },
    "away-proxy-docker": { seen: "172.18.0.1" },
    "away-proxy-admin": { seen: "127.0.0.1", as: "admin" },
    "away-proxy-file": { seen: "127.0.0.1", as: "file" },
    "away-silent-old": { seen: "127.0.0.1", list: [["127.0.0.1", "just now"]], direct: true },
    "away-proxy-silent": { seen: "127.0.0.1", list: [["127.0.0.1", "just now"]], direct: true },
    "home-proxy": { seen: "127.0.0.1" },
    "home-silent": { seen: "127.0.0.1", list: [["127.0.0.1", "just now"]], direct: true },
    "environment-proxy": { seen: "127.0.0.1", as: "env" },
    "lan-proxy": { seen: "127.0.0.1" },
  };
  const AD = {
    way: set ? wayOf : "home",
    draft: scene === "choose-proxy" ? "proxy" : scene === "choose-tailscale" ? "tailscale" : "",
    typed: scene === "choose-proxy" ? "bosh.example.com" : scene === "choose-tailscale" ? NAMES.tailscale : "",
    name: set ? NAMES[wayOf] : "",
    saved: false,
    // The check from away: none, waiting (the code shown), running, noshow, pass, or fail with a reason.
    // proxy: the phone came through one Bosh doesn't trust; old: a pass from before Bosh told those apart;
    // silent: it came through a trusted proxy that didn't say where from.
    away: scene.startsWith("away-")
      ? ({
          "away-proxy-first": "none",
          "away-proxy-other": "none",
          "away-proxy-trusted": "waiting",
          "away-proxy-old": "old",
          "away-proxy-silent": "silent",
          "away-silent-old": "old",
        }[scene] ?? (scene.startsWith("away-proxy") ? "proxy" : scene.slice(5)))
      : [
            "pass",
            "home-running",
            "home-long",
            "home-unreach",
            "home-away",
            "funnel-long",
            "admin",
            "environment",
          ].includes(scene)
        ? "pass"
        : "none",
    // The check from home: none, running, pass, long, proxy, unreach.
    home: scene.startsWith("home-")
      ? scene.slice(5) === "away"
        ? "none"
        : scene.slice(5)
      : scene === "funnel-long"
        ? "long"
        : ["environment-proxy", "lan-proxy"].includes(scene)
          ? "proxy"
          : ["pass", "away-slow", "lan", "admin", "environment"].includes(scene)
            ? "pass"
            : "none",
    // Where this browser is, as the server sees it.
    at: scene === "home-away" ? "away" : "home",
    // The result before a new check from away, put back if it's canceled; "pass" shows above it.
    prev: ["away-waiting", "away-running", "away-noshow"].includes(scene) ? "pass" : "",
    // Only the owner sets or changes the address, unless the server's environment sets it; other administrators
    // read it and run the checks.
    owner: !["admin", "away-proxy-admin"].includes(scene) && !scene.startsWith("environment"),
    // The proxy the phone came through, when Bosh doesn't trust it or it didn't say where the phone is.
    proxy: scene === "away-proxy-other" ? "" : (PROXY[scene]?.seen ?? ""),
    // The mockup's phone comes another way than the proxy Bosh noticed.
    direct: scene === "away-proxy-other",
    // A trusted proxy that said nothing was seen, which sets an earlier pass aside for good.
    doubted: scene === "away-silent-old",
    // The proxy was trusted while the code was open: the phone can check again without scanning.
    again: scene === "away-proxy-trusted",
    // The proxy just trusted from the check, said beside it while its code shows.
    trusted: scene === "away-proxy-trusted" ? "127.0.0.1" : "",
  };
  if (PROXY[scene]) {
    const { seen, list = [], as = "list", direct = false } = PROXY[scene];
    // One on the internet is never suggested: anyone there can send the headers.
    const nearby = !window.boshProxies.onInternet(seen);
    window.boshProxies.follow({
      scene: as,
      list: list.map((e) => [...e]),
      seen: nearby && AD.away !== "silent" ? seen : "",
      you:
        nearby && !direct ? { peer: "127.0.0.1", forwarded: "192.168.1.20" } : { peer: "192.168.1.20", forwarded: "" },
    });
  }
  // The proxy to trust, until it's on the list, wherever it was added: the one the phone came
  // through, else this browser's, else the one Reverse proxies suggests.
  const untrusted = () => (AD.proxy && !window.boshProxies.listed(AD.proxy) ? AD.proxy : window.boshProxies.noticed());
  // A result that only said to trust a proxy is over for good once it's trusted.
  function awayNow() {
    if (AD.away === "proxy" ? window.boshProxies.listed(AD.proxy) : AD.away === "old" && !AD.doubted && !untrusted())
      AD.away = "none";
    // Off the list, one that sends no forwarded header can't be told from a device, so isn't asked about.
    if (AD.away === "silent" && !window.boshProxies.listed(AD.proxy)) {
      AD.away = "none";
      AD.proxy = "";
    }
    return AD.away;
  }
  function homeNow() {
    if (AD.home === "proxy" && !window.boshProxies.yours()) AD.home = "none";
    return AD.home;
  }
  // Whether the check from away applies: not for an address that's at home only.
  const awayApplies = () => AD.way !== "lan";
  const WHEN = "Today at 9:14 AM";

  /* ---------- A code to scan ---------- */

  // A QR code's look, drawn from a seed: three finders, the timing lines and data around them.
  // The mockup's code isn't a real one; the web client draws one of the check page's address.
  function qr(label) {
    const n = 29,
      on = [];
    const finder = (x, y) => {
      for (let i = 0; i < 7; i++)
        for (let j = 0; j < 7; j++) {
          const edge = i === 0 || i === 6 || j === 0 || j === 6,
            core = i >= 2 && i <= 4 && j >= 2 && j <= 4;
          if (edge || core) on.push([x + i, y + j]);
        }
    };
    finder(0, 0);
    finder(n - 7, 0);
    finder(0, n - 7);
    const reserved = (x, y) => (x < 8 && y < 8) || (x > n - 9 && y < 8) || (x < 8 && y > n - 9);
    let s = 0x4f2a9c1e;
    for (let y = 0; y < n; y++)
      for (let x = 0; x < n; x++) {
        if (reserved(x, y)) continue;
        if (x === 6 || y === 6) {
          if ((x + y) % 2 === 0) on.push([x, y]);
          continue;
        }
        s = (s * 1103515245 + 12345) >>> 0;
        if ((s >>> 16) % 100 < 47) on.push([x, y]);
      }
    const d = on.map(([x, y]) => `M${x + 2} ${y + 2}h1v1h-1z`).join("");
    return `<svg class="ad-qr" viewBox="0 0 ${n + 4} ${n + 4}" role="img" aria-label="${esc(label)}"><rect width="${n + 4}" height="${n + 4}" fill="#fff"/><path d="${d}" fill="#000"/></svg>`;
  }

  /* ---------- What each check says ---------- */

  // A step of a report: ok, bad, warn, busy or waiting, with what was found.
  const STEP_ICON = { ok: "check", bad: "cross", warn: "alert", busy: "busy", wait: "dot" };
  function step([state, title, detail = ""]) {
    const label = { ok: "Passed", bad: "Failed", warn: "Caution", busy: "Checking", wait: "Not yet" }[state];
    return `<li class="ad-step is-${state}"><span class="ad-mark">${svg(STEP_ICON[state], state === "busy" ? "spin" : "")}<span class="adm-sr">${label}: </span></span><span class="ad-step-text"><strong>${title}</strong>${detail ? `<small>${detail}</small>` : ""}</span></li>`;
  }
  const steps = (list, label) => `<ul class="ad-steps" aria-label="${esc(label)}">${list.map(step).join("")}</ul>`;
  const mono = (t) => `<span class="mono">${esc(t)}</span>`;

  // The phone's report, step by step: reached, certificate, right server, speed, outside stays outside.
  function awaySteps(r) {
    const n = mono(AD.name);
    const ok = {
      reach: ["ok", "Reached from a phone on mobile data", "Direct, in 84 ms"],
      cert: ["ok", "The certificate is valid", `For ${n}, until Mar 2, 2027`],
      right: ["ok", "It’s this server", "Bosh’s signature matches"],
      speed: ["ok", "41 Mbps", "Enough for 4K from away"],
      outside: ["ok", "Outside counts as away", "Jellyfin apps’ sign-in screen lists no one"],
    };
    const wait = {
      reach: ["wait", "Reached from a phone on mobile data"],
      cert: ["wait", "The certificate is valid"],
      right: ["wait", "It’s this server"],
      speed: ["wait", "Speed"],
      outside: ["wait", "Outside counts as away"],
    };
    const order = ["reach", "cert", "right", "speed", "outside"];
    const pick = (upto, at, failed) =>
      order
        .map((k, i) => (i < upto ? ok[k] : i === upto ? at : wait[k]))
        .map((x, i) => (failed && i > upto ? wait[order[i]] : x));
    switch (r) {
      case "pass":
        return order.map((k) => ok[k]);
      case "running":
        return pick(3, ["busy", "Speed", "Downloading 10 MB… 6.2 MB so far"]);
      case "unreach":
        return pick(0, ["bad", "Nothing answered", `The phone couldn’t open ${n}`], true);
      case "cert":
        return pick(
          1,
          // The ending goes by the address itself, not the markup around it.
          [
            "bad",
            "The certificate isn’t valid",
            `The phone warned about ${n}${possessive(AD.name, "’").slice(AD.name.length)} certificate`,
          ],
          true,
        );
      case "other":
        return pick(2, ["bad", "Another server answered", "It didn’t sign as this Bosh"], true);
      case "slow":
        return [...pick(3, ["warn", "3.1 Mbps", "Enough for 480p from away, not 1080p"]).slice(0, 4), ok.outside];
      case "home":
        return pick(4, [
          "bad",
          "The phone was taken for a device at home",
          `Bosh saw it at ${mono("192.168.65.1")}, so anyone outside would count as home`,
        ]);
      default:
        return [];
    }
  }

  // What to do about each failure, for the way in use.
  function awayFix(r) {
    const n = mono(AD.name),
      w = AD.way,
      ts = w === "funnel" || w === "tailscale";
    const fixes = {
      dns: ts
        ? [`Funnel isn’t on for ${n}. Turn it on as the guide says, then check again.`]
        : [
            `At the company that runs ${mono("example.com")}’s DNS, add an A record for ${mono("bosh")} pointing to ${mono(HOME_IP)}, your home’s address now.`,
            `If your internet provider changes that address, use your DNS company’s dynamic DNS, so the record follows it.`,
          ],
      unreach: ts
        ? [`Check that Tailscale is connected on the server and Funnel is on.`]
        : [
            `On your router, forward TCP port 443 to ${mono("192.168.1.10")}, the computer running your proxy.`,
            `Some internet providers share one address among many homes, so nothing outside can reach yours. Ask them for a public address, or use Tailscale Funnel.`,
          ],
      cert: ts
        ? [`Tailscale gives the certificate: turn on HTTPS certificates in Tailscale’s admin console.`]
        : [
            `Your proxy hasn’t got a certificate for ${n} yet. It gets one from Let’s Encrypt once port 80 or 443 reaches it from the internet; its log says what went wrong.`,
          ],
      other: [
        `${n} may still point to an old address, or the router forwards port 443 to another computer. Forward it to ${mono("192.168.1.10")}.`,
      ],
      slow: [
        `Your home’s upload speed sets what leaves the house. Bosh converts video to fit, so people away get lower quality.`,
        w === "funnel"
          ? `Funnel limits speed of its own; a reverse proxy with a domain doesn’t.`
          : `To share it out, lower Best quality away from home for guests, in <a href="#settings/users">Users</a>.`,
      ],
      home: [
        `Docker Desktop hands Bosh every outside connection from its own address. Put your proxy on Bosh’s Docker network and trust it in <a href="#settings/network">Reverse proxies</a>, so Bosh reads each person’s own address.`,
      ],
    }[r];
    if (!fixes) return "";
    return `<div class="ad-fix"><h4>What to do</h4><ul>${fixes.map((f) => `<li>${f}</li>`).join("")}</ul></div>`;
  }

  // What the phone showed, when nothing reached Bosh: the owner says, and gets the fix.
  function noshow() {
    const opts = [
      ["unreach", "It couldn’t open the page"],
      ["dns", "It couldn’t find the name"],
      ["cert", "It warned about the certificate"],
      ["other", "Something else opened"],
    ];
    return `<fieldset class="ad-saw"><legend>No phone has reached Bosh yet. What did the phone show?</legend>
      <div class="ad-saw-opts">${opts.map(([v, t]) => `<button type="button" class="btn secondary small" data-ad-saw="${v}">${t}</button>`).join("")}</div></fieldset>`;
  }

  // The proxy Bosh doesn't trust: whether it's this person's, what trusting it means, and how to, for
  // whoever can. why: what goes wrong until then, for the check asking.
  // On the internet it may be a service someone uses but doesn't run, and it's never Docker's gateway.
  function aboutTrusting(ip) {
    const net = window.boshProxies.onInternet(ip);
    return `<p>${
      net
        ? "Trust it only if it’s a proxy you run, or a service you’ve put in front of Bosh."
        : "Trust it only if you run a proxy there."
    } Bosh believes whatever a trusted proxy says about where people are, so the wrong one could pass a stranger off as someone at home.</p>${
      net
        ? ""
        : `<p>Not sure, or Bosh runs in Docker? Leave it until you’ve read ${guide("trust-the-proxy", "how to tell if it’s yours")}.</p>`
    }`;
  }
  function trustNotice(ip, why, attr) {
    const P = window.boshProxies,
      net = P.onInternet(ip);
    const notice = (title, rest) =>
      `<div class="notice rp-suggest ad-trust">${svg("proxy")}<div><p><strong>${title}</strong> ${why}</p>${rest}</div></div>`;
    // Another administrator can't answer for the owner, so isn't asked whose it is.
    if (!P.where() && !P.canEdit()) return notice(`Only Simon, the owner, can trust ${mono(ip)}.`, "");
    // One on the internet is added in Reverse proxies, which asks again. A service in front of Bosh
    // answers from many addresses, so trusting this one alone wouldn't do.
    const how = P.where()
      ? `<p>To trust it, add it to ${P.where()}. Then restart Bosh.</p>`
      : net
        ? `<p>To trust it, add it in <a class="ad-guide" href="#settings/network">Reverse proxies</a>. A service in front of Bosh has many addresses, so add them all.</p>`
        : P.isGateway(ip)
          ? `<p>To trust it, add it in <a class="ad-guide" href="#settings/network">Reverse proxies</a>.</p>`
          : `<button type="button" class="btn secondary small" ${attr}>Trust ${esc(ip)}</button>`;
    return notice(`Is ${mono(ip)} your proxy?`, `${aboutTrusting(ip)}${how}`);
  }

  // The check from away asks about the proxy: before any phone, or once a phone came through it.
  const asksAway = () => awayApplies() && ["none", "old", "proxy"].includes(awayNow()) && untrusted();
  const oldPass = `<p class="ad-status">Last passed Dec 12 at 9:14 AM, but that phone may have been at home.</p>`;
  function proxyBody() {
    const r = awayNow(),
      ip = untrusted(),
      came = r === "proxy",
      at = `${mono(ip)} (${window.boshProxies.place(ip)})`;
    const found = came
      ? ["warn", "The phone came through a proxy Bosh doesn’t trust", `Through ${at}`]
      : ["warn", "Requests come through a proxy Bosh doesn’t trust", `From ${at}`];
    const old = r === "old" ? oldPass : "";
    return `${old}${steps([found], "What Bosh found")}
      ${trustNotice(ip, "Until it’s trusted, every phone that comes through it seems to be away, even one at home.", "data-ad-trust-away")}
      <p class="ad-when">${
        came
          ? `A phone tried ${WHEN.replace("Today", "today")}.`
          : window.boshProxies.canEdit()
            ? "If it isn’t your proxy, you can still check from a phone."
            : "You can still check from a phone."
      }</p>
      <div class="row-actions"><button type="button" class="btn secondary" data-ad-away>${came ? "Check again" : "Check from a phone"}</button></div>`;
  }

  // The phone came through a proxy on the list that gave no address for it: nothing to trust, so no notice.
  const silentFix = (whose) =>
    `<p class="ad-status">Set it to send ${whose} address in ${mono("X-Forwarded-For")}, then check again.</p>`;
  const silentBody = () =>
    `${steps([["warn", "Your proxy didn’t say where the phone is", `Through ${mono(AD.proxy)} (${window.boshProxies.place(AD.proxy)})`]], "What Bosh found")}
      ${silentFix("the phone’s")}
      <p class="ad-when">A phone tried ${WHEN.replace("Today", "today")}.</p>
      <div class="row-actions"><button type="button" class="btn secondary" data-ad-away>Check again</button></div>`;

  function awayBody() {
    const r = awayNow(),
      n = mono(AD.name);
    if (asksAway()) return proxyBody();
    if (r === "silent") return silentBody();
    if (r === "old")
      return `${oldPass}
        <div class="row-actions"><button type="button" class="btn primary" data-ad-away>Check from a phone</button></div>`;
    // A Tailscale address is checked from a phone on Tailscale; the others from a phone on mobile data alone.
    const phone =
      AD.way === "tailscale" ? "a phone on mobile data, with Tailscale on" : "a phone on mobile data, with Wi-Fi off";
    if (r === "none")
      return `<p class="ad-status">Not checked yet.</p>
        <div class="row-actions"><button type="button" class="btn primary" data-ad-away>Check from a phone</button></div>`;
    if (r === "waiting" || r === "running" || r === "noshow")
      return `<div class="ad-scan">
          ${qr(`A code that opens the check at ${AD.name}`)}
          <div class="ad-scan-text" role="status">
            <p class="ad-scan-lead">${AD.again && r === "waiting" ? `Turn Wi-Fi off on the phone and press Check again there, or scan this.` : `Scan this with ${phone}.`}</p>
            <p class="ad-scan-addr">Or open ${mono(AD.name + "/away-check")} and enter <span class="mono ad-code">KQ7-4F2</span></p>
            ${r === "waiting" && AD.way !== "tailscale" ? `<p class="ad-here"><a class="btn secondary small" href="away-check.html?scene=running" target="_blank" rel="noopener">Open the check on this phone${svg("external")}<span class="adm-sr"> (opens in a new tab)</span></a><span>Turn Wi-Fi off first.</span></p>` : ""}
            ${r === "waiting" ? `<p class="ad-wait">${svg("busy", "spin")}Waiting for the phone… The code works for 10 minutes.</p>` : ""}
            ${r === "running" ? steps(awaySteps("running"), "The check, so far") : ""}
            ${r === "noshow" ? noshow() : ""}
            <div class="row-actions"><button type="button" class="btn quiet" data-ad-cancel>Cancel</button></div>
          </div>
        </div>`;
    if (r === "wifi")
      return `<div class="notice caution" role="status">${svg("alert")}<div><p><strong>The phone was at home.</strong> It reached Bosh over your Wi-Fi, which doesn’t show what people away see. Turn Wi-Fi off on the phone and scan again.</p><button type="button" class="btn secondary small" data-ad-away>Show the code again</button></div></div>`;
    if (r === "dns" || r === "elsewhere") {
      const what =
        r === "dns"
          ? [["bad", `${n} isn’t found`, "Bosh looked it up, and so did the phone"]]
          : [
              [
                "warn",
                `${n} leads to ${mono("198.51.100.24")}`,
                `Your home’s address is ${mono(HOME_IP)}. If a proxy service stands in front of Bosh, that’s expected: check from a phone.`,
              ],
            ];
      return `${steps(what, "What Bosh found")}${r === "dns" ? awayFix("dns") : `<div class="ad-fix"><h4>What to do</h4><ul><li>If it’s an old address, change the A record for ${mono("bosh")} to ${mono(HOME_IP)}, and use your DNS company’s dynamic DNS so it follows your home’s address.</li></ul></div>`}
        <div class="row-actions"><button type="button" class="btn ${r === "dns" ? "secondary" : "primary"}" data-ad-away>Check from a phone</button></div>`;
    }
    const failed = ["unreach", "cert", "other", "home"].includes(r);
    const report =
      r === "pass"
        ? `<p class="ad-status">Reached directly in 84 ms, with a valid certificate, at 41 Mbps.</p><details class="ad-more"><summary>What was checked</summary>${steps(awaySteps(r), "The check from away")}</details>`
        : steps(awaySteps(r), "The check from away");
    return `${report}
      ${awayFix(r)}
      <p class="ad-when">${failed ? "Checked" : "Last checked"} ${WHEN.replace("Today", "today")}, from a phone on mobile data.</p>
      <div class="row-actions"><button type="button" class="btn ${failed ? "primary" : "secondary"}" data-ad-away>Check again</button></div>`;
  }

  function awayPill() {
    return (
      {
        none: asksAway() ? '<span class="pill late">Not checked</span>' : "",
        proxy: '<span class="pill late">Not checked</span>',
        old: '<span class="pill late">Not checked</span>',
        silent: '<span class="pill late">Not checked</span>',
        waiting: `<span class="pill">${svg("busy", "spin")}Checking</span>`,
        running: `<span class="pill">${svg("busy", "spin")}Checking</span>`,
        noshow: `<span class="pill">${svg("busy", "spin")}Checking</span>`,
        pass: '<span class="pill ok">Passed</span>',
        slow: '<span class="pill late">Slow</span>',
        elsewhere: '<span class="pill late">Check from a phone</span>',
        wifi: '<span class="pill late">Not checked</span>',
      }[awayNow()] ?? '<span class="pill bad">Failed</span>'
    );
  }

  /* ---------- The check from home ---------- */

  function homeSteps(r) {
    const n = mono(AD.name);
    if (r === "running")
      return [
        ["busy", `This browser is opening ${n}`],
        ["wait", "Devices at home this week"],
      ];
    if (r === "pass" && overTailscale())
      return [
        [
          "warn",
          "This browser came over Tailscale",
          `From ${mono("100.101.7.20")}. Bosh couldn’t confirm a direct connection on your home network`,
        ],
        ["ok", "Devices at home this week", "None came the long way"],
      ];
    if (r === "pass")
      return [
        [
          "ok",
          "This browser reached Bosh directly",
          `From ${mono("192.168.1.20")}, at home, through Caddy on this computer`,
        ],
        ["ok", "Devices at home this week", "All came directly"],
      ];
    if (r === "long" && AD.way === "funnel")
      return [
        [
          "warn",
          "This browser came over Tailscale",
          `From ${mono("100.101.7.20")}. Bosh couldn’t confirm a direct connection on your home network`,
        ],
        [
          "bad",
          "The living room TV came the long way",
          `It doesn’t run Tailscale, so it reached Bosh through Funnel’s relay, from ${mono(HOME_IP)}, your home’s own address. Yesterday at 8:40 PM.`,
        ],
      ];
    if (r === "long")
      return [
        [
          "bad",
          "This browser came the long way",
          `It reached Bosh from ${mono(HOME_IP)}, your home’s own address: out to the internet and back`,
        ],
        ["bad", "The living room TV and Priya’s iPad did too", "This week"],
      ];
    if (r === "proxy")
      return [
        [
          "bad",
          "This browser came through a proxy Bosh doesn’t trust",
          `Through ${mono(window.boshProxies.yours())} (${window.boshProxies.place(window.boshProxies.yours())}), which says it’s passing on ${mono("192.168.1.20")}`,
        ],
      ];
    if (r === "silent")
      return [
        [
          "warn",
          "Your proxy didn’t say where this browser is",
          `Through ${mono(PROXY[scene].seen)} (${window.boshProxies.place(PROXY[scene].seen)})`,
        ],
      ];
    if (r === "unreach") return [["bad", `This browser couldn’t open ${n}`, "At home, the name leads nowhere"]];
    return [];
  }

  // This scene shows a tailnet connection without a known direct endpoint at home.
  const overTailscale = () => ["tailscale", "funnel"].includes(AD.way);

  const guide = (anchor, label = "How to do it") =>
    `<a class="ad-guide" href="https://bosh.media/docs/managing-your-server/away-from-home/#${anchor}" target="_blank" rel="noopener noreferrer">${label}<span class="adm-sr"> (opens in a new tab)</span></a>`;

  function homeFix(r) {
    const n = mono(AD.name);
    if (r === "silent") return silentFix("this browser’s");
    if (r === "long" && AD.way === "funnel")
      return `<div class="ad-fix"><h4>What to do</h4><ul>
        <li>Install Tailscale on the TV where it can run (Apple TV, Android TV and Fire TV can).</li>
        <li>A TV that can’t uses Bosh on this network, at ${mono(LAN)}.</li></ul>
        ${guide("at-home-with-funnel")}</div>`;
    if (r === "long" || r === "unreach")
      return `<div class="ad-fix"><h4>What to do, either of</h4><ul>
        <li><strong>Point the name at the server in your home’s DNS.</strong> In your router’s local DNS, or your own DNS server, send ${n} to ${mono("192.168.1.10")}. Devices at home then go straight to your proxy. ${guide("at-home-with-your-domain", "How to do it")}</li>
        <li><strong>Turn on NAT loopback on your router</strong> (also called hairpin NAT or NAT reflection), if it has it. Devices at home then stay inside your router.</li></ul></div>`;
    // Asked once on the page: trusting it there checks from home again too.
    if (r === "proxy" && asksAway() && untrusted() === window.boshProxies.yours())
      return `<p class="ad-status">Check from away, above, says what to do.</p>`;
    if (r === "proxy")
      return trustNotice(
        window.boshProxies.yours(),
        "Until it’s trusted, everyone who comes through it counts as away, and shares one address for sign-in limits.",
        "data-ad-trust",
      );
    return "";
  }

  function homeBody() {
    const r = homeNow();
    if (AD.at === "away")
      return `<p class="ad-status">This browser is away from home, in Portugal (${mono("81.2.69.142")}). Run this check from a device at home.</p>
        <div class="row-actions"><button type="button" class="btn secondary" aria-disabled="true">Check from this browser</button></div>`;
    if (r === "none")
      return `<p class="ad-status">Not checked yet.</p>
        <div class="row-actions"><button type="button" class="btn ${!awayApplies() || AD.away === "pass" ? "primary" : "secondary"}" data-ad-home>Check from this browser</button></div>`;
    if (r === "running")
      return `<div role="status">${steps(homeSteps("running"), "The check from home, so far")}</div>`;
    const ok = r === "pass";
    const report = ok
      ? `<p class="ad-status">${overTailscale() ? "Bosh couldn’t confirm a direct connection over Tailscale at home, so this browser counts as away." : "Devices at home reach Bosh directly."}</p><details class="ad-more"><summary>What was checked</summary>${steps(homeSteps(r), "The check from home")}</details>`
      : steps(homeSteps(r), "The check from home");
    return `${report}
      ${homeFix(r)}
      <p class="ad-when">${ok ? "Last checked" : "Checked"} ${WHEN.replace("Today", "today")}.</p>
      <div class="row-actions"><button type="button" class="btn ${ok || r === "silent" ? "secondary" : "primary"}" data-ad-home>Check again</button></div>`;
  }

  function homePill() {
    if (AD.at === "away" && homeNow() === "none") return "";
    return (
      {
        none: "",
        running: `<span class="pill">${svg("busy", "spin")}Checking</span>`,
        silent: '<span class="pill late">Not checked</span>',
        pass: overTailscale() ? '<span class="pill late">Over Tailscale</span>' : '<span class="pill ok">Passed</span>',
      }[homeNow()] ?? '<span class="pill bad">Failed</span>'
    );
  }

  /* ---------- The page ---------- */

  function wayChoice() {
    const cur = AD.draft || AD.way;
    return `<fieldset class="ad-ways"><legend>How it’s reached</legend>
      ${Object.entries(WAYS)
        .map(
          ([id, [name, line]]) =>
            `<label class="ad-way${id === cur ? " is-on" : ""}"><input type="radio" name="ad-way" value="${id}"${id === cur ? " checked" : ""}><span><strong>${name}</strong><small>${line}</small></span></label>`,
        )
        .join("")}
    </fieldset>`;
  }

  // Setting up a way: its guide, then the address, with what Bosh found filled in.
  function setupForm() {
    const w = AD.draft;
    if (!w || w === "home") return "";
    const hint = {
      tailscale: "Bosh found this name from Tailscale on this computer.",
      funnel: "Bosh found this name from Tailscale on this computer.",
      proxy: "The name your proxy answers at, with its certificate.",
      lan: "The name your home’s DNS points at the server, with its certificate.",
    }[w];
    const found = `<p class="hint" id="ad-name-hint">${hint}</p>`;
    return `<form id="ad-form" class="ad-form" novalidate>
      <p class="ad-guide-line"><a class="btn secondary small" href="https://bosh.media/docs/${GUIDES[w]}" target="_blank" rel="noopener noreferrer">Set up ${esc(WAYS[w][0].replace(/^A /, "a "))}${svg("external")}<span class="adm-sr"> (opens in a new tab)</span></a></p>
      <div class="field"><label for="ad-name">Bosh’s address</label>
        <div class="ad-name-row"><span class="ad-scheme mono" aria-hidden="true">https://</span><input id="ad-name" class="mono" value="${esc(AD.typed)}" spellcheck="false" autocomplete="off" autocapitalize="none" inputmode="url" aria-describedby="ad-name-hint"></div>
        ${found}</div>
      <div class="row-actions"><button class="btn primary">Use this address</button><button type="button" class="btn quiet" data-ad-cancel-way>Cancel</button></div>
    </form>`;
  }

  function addressSection() {
    if (AD.way === "home")
      return `<section class="pb-section ad" aria-labelledby="ad-h">
        <div class="pb-head"><h2 id="ad-h" class="ad-big" tabindex="-1">Only at home</h2></div>
        ${addresses({ page: true })}
        <p class="ad-why">Once Bosh has its own address, people can install it as an app, keep downloads, and use passkeys and notifications, at home as well as away.</p>
        ${AD.owner ? wayChoice() + setupForm() : lock()}
      </section>`;
    const where = AD.way === "lan" ? "at home" : "at home and away";
    const actions = AD.draft
      ? wayChoice() + setupForm()
      : `<div class="row-actions"><button type="button" class="btn secondary small" data-ad-copy-url="https://${esc(AD.name)}">${svg("copy")}Copy the address</button>${AD.owner ? `<button type="button" class="btn quiet small" data-ad-change>Change how it’s reached…</button>` : ""}</div>${AD.owner ? "" : lock()}`;
    return `<section class="pb-section ad" aria-labelledby="ad-h">
      <div class="pb-head"><h2 id="ad-h" class="ad-big" tabindex="-1">Use <span class="mono ad-name">${esc(AD.name)}</span> ${where}</h2><span class="saved-note" id="saved-ad"${AD.saved ? "" : " hidden"}>${svg("check")}Saved</span></div>
      <dl class="facts ad-facts">
        <div><dt>Reached through</dt><dd>${WAYS[AD.way][0]}</dd></div>
      </dl>
      ${actions}
      ${AD.draft ? "" : addresses({ page: true })}
    </section>`;
  }

  /* ---------- Handing the address out ---------- */

  // Wherever Bosh hands its address out (Network, the Address page, an invitation, Quick
  // Connect), both go together: Bosh's address first and larger, then the address on this
  // network, smaller, for a TV or app at home. Before Bosh's address is set, only the latter.
  // page: the Address page and Network's summary, where Bosh's address has its own line already.
  function addresses({ path = "", purpose = "For a TV or app at home", page = false, label } = {}) {
    const main = AD.way === "home" ? "" : `https://${AD.name}${path}`,
      local = LAN + path;
    const row = (kind, name, url, line) =>
      `<li class="ad-hand-row is-${kind}"><span class="ad-hand-text"><span class="ad-hand-name">${name}</span><span class="mono ad-url">${esc(url).replaceAll("/", "/<wbr>")}</span>${line ? `<small>${line}</small>` : ""}</span><button type="button" class="btn ${kind === "main" ? "secondary" : "quiet"} small" data-ad-copy-url="${esc(url)}"${kind === "local" ? " data-ad-local" : ""}>${svg("copy")}Copy<span class="adm-sr"> ${kind === "main" ? "Bosh’s address" : "the address on this network"}</span></button></li>`;
    return `<div class="ad-hand${page ? " is-page" : ""}"><ul>${
      main && !page ? row("main", label || "Bosh’s address", main) : ""
    }${row("local", "On this network", local, purpose)}</ul><p class="hint ad-copied" role="status"></p></div>`;
  }
  // At the address on this network (plain HTTP), what needs Bosh's address says so where it's
  // asked for: the Download menu, installing, passkeys. A link opens the same page at Bosh's
  // address. These never work over plain HTTP, so the link strands nothing. No banner, no
  // redirect. Before Bosh's address is set, who sets it up. lead: "Downloads need".
  const openAt = () =>
    AD.way === "home"
      ? "An administrator sets it up in Settings → Network → Address."
      : `<a class="ad-open" href="https://${esc(AD.name)}/${esc(location.hash)}">Open this page at <span class="mono">${esc(AD.name)}</span></a>`;
  const needs = (lead) => `<strong>${lead} Bosh’s address.</strong> ${openAt()}`;
  // Copying an address, wherever it's handed out. For an administrator, the local one adds
  // what it lacks, once Bosh's address is there to point to.
  document.addEventListener("click", (e) => {
    const b = e.target.closest("[data-ad-copy-url]");
    if (!b) return;
    const url = b.dataset.adCopyUrl,
      local = "adLocal" in b.dataset,
      said = `Copied ${local ? "the address on this network" : "Bosh’s address"}.${local && AD.way !== "home" && mock.admin ? " Downloads and passkeys need Bosh’s address." : ""}`;
    navigator.clipboard?.writeText(url).catch(() => {});
    const out = b.closest(".ad-hand, .ad, .ad-sum")?.querySelector(".ad-copied");
    // Emptied first, so a second copy is announced again.
    if (out) {
      out.textContent = "";
      setTimeout(() => (out.textContent = said), 50);
    } else A.say(said);
  });

  // It's read and checked here: the owner alone changes it, or the server's environment sets it.
  const lock = () =>
    `<p class="rp-locked">${svg("lock")}<span>${scene.startsWith("environment") ? `Set by <span class="mono">BOSH_ADDRESS</span> and <span class="mono">BOSH_ADDRESS_WAY</span> in the server’s environment.` : "Only Simon, the owner, changes this."}</span></p>`;

  function checksSections() {
    if (AD.way === "home") return "";
    const busy = ["waiting", "running", "noshow"].includes(AD.away);
    // Only the tailnet finds a Tailscale name, so Bosh doesn't look it up.
    return `${
      AD.way === "tailscale"
        ? ""
        : `<section class="pb-section ad-check" aria-labelledby="ad-health-h">
        <div class="pb-head"><h2 id="ad-health-h">Address health</h2></div>
        ${
          AD.away === "dns"
            ? '<p class="ad-health-bad">DNS couldn’t find the address an hour ago. Check the spelling and your DNS settings.</p>'
            : AD.away === "elsewhere"
              ? '<p class="ad-health-caution">The address pointed somewhere else an hour ago. If a proxy service stands in front of Bosh, that’s expected. If not, check your home’s public address and DNS settings.</p>'
              : "<p>DNS found the address an hour ago. Run a check below to test the connection.</p>"
        }
      </section>`
    }${
      awayApplies()
        ? `<section class="pb-section ad-check" aria-labelledby="ad-away-h">
        <div class="pb-head"><h2 id="ad-away-h" tabindex="-1">Check from away</h2>${awayPill()}${AD.trusted && AD.away === "waiting" ? `<span class="saved-note">${svg("check")}Trusted ${esc(AD.trusted)}</span>` : ""}</div>
        ${busy && AD.prev === "pass" ? `<p class="ad-earlier">Last passed ${WHEN.replace("Today", "today")}.</p>` : ""}
        <div class="ad-body" id="ad-away">${awayBody()}</div>
      </section>`
        : ""
    }
      <section class="pb-section ad-check" aria-labelledby="ad-home-h">
        <div class="pb-head"><h2 id="ad-home-h" tabindex="-1">Check from home</h2>${homePill()}</div>
        <div class="ad-body" id="ad-home">${homeBody()}</div>
      </section>`;
  }

  function page() {
    return `${A.areaHead("network", { title: "Address", back: ["#settings/network", "Network"], guide: "address" })}
      ${addressSection()}
      ${checksSections()}`;
  }

  // Network's own page leads with a line about the address. Each check is passed, failed or
  // pending, as its own pill says: slow passes; the phone at home or a name leading elsewhere is pending.
  const awayIs = () =>
    !awayApplies() || ["pass", "slow"].includes(awayNow())
      ? "passed"
      : ["none", "waiting", "running", "noshow", "wifi", "elsewhere", "proxy", "old", "silent"].includes(awayNow())
        ? "pending"
        : "failed";
  const homeIs = () =>
    homeNow() === "pass" ? "passed" : ["none", "running", "silent"].includes(homeNow()) ? "pending" : "failed";
  function summary() {
    const both = [awayIs(), homeIs()],
      bad = both.includes("failed");
    const status =
      AD.way === "home"
        ? ""
        : bad
          ? '<span class="pill bad">A check failed</span>'
          : both.every((c) => c === "passed")
            ? '<span class="pill ok">Checked</span>'
            : '<span class="pill">Not checked</span>';
    return `<section class="pb-section ad-sum" aria-labelledby="ad-sum-h">
      <div class="pb-head"><h2 id="ad-sum-h">Address</h2>${status}</div>
      <div class="ad-sum-main"><a class="ad-sum-link" href="#settings/network/address">${svg("globe")}<span>${
        AD.way === "home"
          ? `<strong>Only at home</strong><small>Set up Bosh’s address to watch away from home too</small>`
          : `<strong class="mono">${esc(AD.name)}</strong><small>${AD.way === "lan" ? "At home only" : `At home and away, through ${{ proxy: "a reverse proxy", tailscale: "Tailscale", funnel: "Tailscale Funnel" }[AD.way]}`}${bad ? " · see what failed" : ""}</small>`
      }</span>${svg("right", "nav-go")}</a>${
        AD.way === "home"
          ? ""
          : `<button type="button" class="btn secondary small" data-ad-copy-url="https://${esc(AD.name)}">${svg("copy")}Copy<span class="adm-sr"> Bosh’s address</span></button>`
      }</div>
      ${addresses({ page: true })}
    </section>`;
  }

  /* ---------- Changing it ---------- */

  const onPage = () => location.hash.startsWith("#settings/network/address");
  const redraw = (focus) => {
    if (!onPage()) return;
    // A result that arrives by itself leaves focus where it was, or on its check's heading.
    const was = document.activeElement,
      caret = was?.id === "ad-name" ? [was.selectionStart, was.selectionEnd] : null,
      check = was?.closest(".ad-check")?.getAttribute("aria-labelledby");
    route();
    if (focus) return document.querySelector(focus)?.focus();
    const back = (was?.id && document.getElementById(was.id)) || (check && document.getElementById(check));
    back?.focus({ preventScroll: true });
    if (caret) back?.setSelectionRange?.(...caret);
  };
  // Each check keeps its own timers, so starting one never stops the other.
  const timers = { away: [], home: [] };
  const clear = (which) =>
    (which ? [which] : ["away", "home"]).forEach((k) => {
      timers[k].forEach(clearTimeout);
      timers[k] = [];
    });
  // Another address, or none: nothing the checks found is about it.
  const forget = () => {
    clear();
    AD.away = AD.home = "none";
    AD.prev = AD.homePrev = AD.proxy = AD.trusted = "";
    AD.again = false;
  };
  const after = (which, ms, fn) => timers[which].push(setTimeout(fn, ms));
  // Leaving the page ends a check in flight; coming back shows what was there before it.
  addEventListener("hashchange", () => {
    if (onPage()) return;
    clear();
    if (["waiting", "running", "noshow"].includes(AD.away)) AD.away = AD.prev || "none";
    if (AD.home === "running") AD.home = AD.homePrev || "none";
    AD.homePrev = "";
    AD.prev = "";
    AD.again = false;
  });

  // again: the phone that came through a proxy, trusted since, is still on its page.
  function startAway(said = "A code to scan is showing. Waiting for the phone.", again = false, trusted = "") {
    clear("away");
    AD.again = again;
    AD.trusted = trusted;
    // What it said before, put back if this one is canceled.
    if (!["waiting", "running", "noshow"].includes(AD.away)) AD.prev = AD.away;
    AD.away = "waiting";
    redraw("#ad-away-h");
    A.say(said);
    // The mockup's phone scans after a moment and checks.
    after("away", 3500, () => {
      if (AD.away !== "waiting") return;
      AD.again = false;
      // A phone through a proxy Bosh doesn't trust stops here: the code isn't used up.
      if (untrusted() && !AD.direct) {
        AD.proxy = untrusted();
        AD.away = "proxy";
        AD.prev = "";
        redraw();
        return A.say("The phone came through a proxy Bosh doesn’t trust. Bosh can’t tell whether it was away.");
      }
      AD.away = "running";
      redraw();
      A.say("The phone reached Bosh. Checking.");
      after("away", 3000, () => {
        if (AD.away !== "running") return;
        AD.away = "pass";
        AD.prev = "";
        redraw();
        A.say("The check from away passed.");
      });
    });
  }
  function startHome(focus = "#ad-home-h") {
    clear("home");
    if (AD.home !== "running") AD.homePrev = AD.home;
    AD.home = "running";
    redraw(focus);
    after("home", 2200, () => {
      if (AD.home !== "running") return;
      AD.homePrev = "";
      if (window.boshProxies.yours()) {
        AD.home = "proxy";
        redraw();
        return A.say("The check from home failed.");
      }
      AD.home = "pass";
      redraw();
      A.say(
        overTailscale()
          ? "The check from home is done. Bosh couldn’t confirm a direct connection over Tailscale at home, so this browser counts as away."
          : "The check from home passed. Devices at home reach Bosh directly.",
      );
    });
  }

  function save() {
    const w = AD.draft,
      name = document
        .getElementById("ad-name")
        .value.trim()
        .replace(/^https?:\/\//i, "")
        .replace(/\/$/, "")
        .replace(/\.$/, "")
        .toLowerCase();
    // A name with a dot, each label not starting or ending with a hyphen, a port if it needs one; never an IP address.
    const label = "[a-z0-9](?:[a-z0-9-]*[a-z0-9])?";
    const ok = new RegExp(`^${label}(?:\\.${label})+(?::\\d{1,5})?$`).test(name) && !/^[\d.]+(?::\d+)?$/.test(name);
    if (!ok) {
      const field = document.getElementById("ad-name");
      field.setAttribute("aria-invalid", "true");
      document.getElementById("ad-name-hint").outerHTML =
        `<p class="field-error" id="ad-name-hint" role="alert">${svg("alert")}Type a name, like bosh.example.com, with a port only if it needs one. An IP address has no certificate.</p>`;
      return field.focus();
    }
    // The same address the same way: nothing changes, and the checks stand.
    if (w === AD.way && name === AD.name) {
      AD.draft = "";
      return redraw("#ad-h");
    }
    const done = () => {
      forget();
      AD.way = w;
      AD.name = name;
      AD.draft = "";
      AD.saved = true;
      const S = window.boshSafety?.K;
      if (S) {
        // Passkeys move with the address when they belonged to the old name.
        if (S.pkName === S.awayName) S.pkName = name;
        S.awayName = name;
        // Signing in safely: an address gives passkeys a name; the internet brings the firm offer.
        S.away = true;
        S.internet = ["funnel", "proxy"].includes(w);
      }
      redraw("#ad-h");
      // Signing in safely's firm offer follows, for an administrator without two-step, once the sign-in is on the internet.
      if (["funnel", "proxy"].includes(w)) setTimeout(() => window.boshSafety?.offer(), 300);
      else A.say(`Saved. Use ${name} ${w === "lan" ? "at home" : "at home and away"}.`);
    };
    const onInternet = ["funnel", "proxy"].includes(w) && !["funnel", "proxy"].includes(AD.way);
    const internet = () =>
      A.askFirst({
        title: `Put Bosh’s sign-in on the internet at ${esc(name)}?`,
        body: `<ul class="ad-ask"><li>Anyone who finds the address can try a password. Bosh slows guessing and tells you about it.</li><li>Jellyfin apps can sign in from anywhere, by the same rules.</li><li>Everyone at home uses this address too, once it’s checked.</li></ul>`,
        confirm: `Use ${esc(name)}`,
        danger: false,
        onConfirm: done,
      });
    const reach = (way) => ({ lan: 0, tailscale: 1, funnel: 2, proxy: 2 })[way] ?? 0;
    const narrower =
      AD.name && reach(w) < reach(AD.way)
        ? w === "lan"
          ? `Away, nothing plays, and Jellyfin apps away lose Bosh.`
          : `People without Tailscale, friends among them, can’t reach it.`
        : "";
    // A new name leaves what was made at the old one behind, so it asks first.
    if (AD.name && name !== AD.name)
      return A.askFirst({
        title: `Move Bosh from ${esc(AD.name)} to ${esc(name)}?`,
        body: `<p>${mono(AD.name)} stops working. Installed apps, downloads, notifications and passkeys made there stay behind: each device installs, downloads and signs up again at ${mono(name)}.</p>${narrower ? `<p>${narrower}</p>` : ""}`,
        confirm: `Move to ${esc(name)}`,
        onConfirm: () => (onInternet ? setTimeout(internet, 50) : done()),
      });
    // Keeping the name but reaching fewer people (away to home only, Funnel to Tailscale) asks first too.
    if (narrower)
      return A.askFirst({
        title: w === "lan" ? "Stop watching away from home?" : "Only devices with Tailscale?",
        body: `<p>${w === "lan" ? `${mono(name)} keeps working at home. ` : ""}${narrower}</p>`,
        confirm: w === "lan" ? "Use it at home only" : "Use Tailscale only",
        onConfirm: done,
      });
    if (onInternet) return internet();
    done();
  }

  function mount(parts) {
    const body = document.querySelector(".settings-body");
    if (!body || body.dataset.adMounted) return;
    body.dataset.adMounted = "1";
    body.addEventListener("change", (e) => {
      if (e.target.name !== "ad-way") return;
      const w = e.target.value;
      if (w === "home") {
        if (AD.way === "home") {
          AD.draft = "";
          return redraw();
        }
        return A.askFirst({
          title: "Stop watching away from home?",
          body: `<p>${mono(AD.name)} stops working for everyone, at home too. Installed apps, downloads and passkeys made there stay behind.</p>`,
          confirm: "Use Bosh at home only",
          onConfirm: () => {
            forget();
            const S = window.boshSafety?.K;
            if (S) S.away = S.internet = false;
            AD.way = "home";
            AD.draft = "";
            AD.name = "";
            AD.saved = true;
            redraw("#ad-h");
          },
        });
      }
      AD.draft = w;
      // A name of your own carries over between the ways that use one; Tailscale's ways use Tailscale's.
      const own = (x) => ["proxy", "lan"].includes(x);
      AD.typed = w === AD.way || (own(w) && own(AD.way)) ? AD.name : own(w) ? "" : NAMES[w];
      redraw("#ad-name");
    });
    // Kept as it's typed, so a check that finishes meanwhile doesn't put the old name back.
    body.addEventListener("input", (e) => {
      if (e.target.id === "ad-name") AD.typed = e.target.value;
    });
    body.addEventListener("submit", (e) => {
      if (e.target.id !== "ad-form") return;
      e.preventDefault();
      save();
    });
    body.addEventListener("click", (e) => {
      const t = e.target;
      if (t.closest("[data-ad-away]")) return startAway();
      if (t.closest("[data-ad-home]")) return startHome();
      if (t.closest("[data-ad-cancel]")) {
        clear("away");
        AD.away = AD.prev || "none";
        AD.prev = "";
        AD.again = false;
        return redraw("#ad-away-h");
      }
      const saw = t.closest("[data-ad-saw]");
      if (saw) {
        clear("away");
        AD.away = saw.dataset.adSaw;
        AD.prev = "";
        return redraw("#ad-away-h");
      }
      const ip = t.closest("[data-ad-trust]") ? window.boshProxies.yours() : untrusted();
      if (t.closest("[data-ad-trust]"))
        return window.boshProxies.trust(ip, () => {
          A.say(`Trusted ${ip}. Checking from home again.`);
          startHome();
        });
      // Trusting it goes straight on to the code: the one already open, if a phone tried it.
      if (t.closest("[data-ad-trust-away]")) {
        // The check from home may have failed for the same proxy, so it runs again too.
        const homeToo = AD.home === "proxy" && ip === window.boshProxies.yours();
        return window.boshProxies.trust(ip, () => {
          const tried = AD.away === "proxy";
          if (homeToo) startHome("");
          startAway(
            `Trusted ${ip}. ${tried ? "Turn Wi-Fi off on the phone and press Check again there, or scan the code showing." : "A code to scan is showing. Waiting for the phone."}`,
            tried,
            ip,
          );
        });
      }
      if (t.closest("[data-ad-change]")) {
        AD.draft = AD.way;
        AD.typed = AD.name;
        return redraw('input[name="ad-way"]:checked');
      }
      if (t.closest("[data-ad-cancel-way]")) {
        AD.draft = "";
        return redraw("#ad-h");
      }
    });
  }

  // Wrap Network: the summary first on its page, and the Address page under it.
  const network = window.boshAreas.network;
  window.boshAreas.network = {
    page: (parts) => {
      if (parts[2] === "address") return page();
      return network.page(parts).replace(/(<\/header>(?:<p class="notice[^]*?<\/p>)?)/, `$1${summary()}`);
    },
    mount: (parts) => {
      network.mount(parts);
      if (parts[2] === "address") mount(parts);
    },
  };

  /* ---------- "Watch away from home too?" ---------- */

  // Asked of the owner at the moments it matters (specs/remote.md#setting-it-up), while nothing plays away.
  function prompt(moment) {
    const why = {
      invite:
        "Someone who lives elsewhere needs an address that works away from home. Setup opens in a new tab so you can keep the invitation link.",
      quick: "Jellyfin apps lose touch with Bosh when they leave the house unless it has an address that works away.",
      phone: "Give Bosh one address so you can use this phone at home and away and keep your downloads in one place.",
    }[moment];
    A.openDialog(
      `<span class="confirm-chip">${svg("globe")}</span><h2 id="adm-dialog-title">Watch away from home too?</h2>
      <div class="dialog-lede"><p>${why}</p></div>
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Not now</button><a class="btn primary" href="#settings/network/address" ${moment === "invite" ? 'target="_blank" rel="noopener"' : ""} data-close>Set up an address</a></div>`,
      false,
    );
    A.dialogEl().querySelector(".btn.primary").focus();
  }

  window.boshAddress = { AD, prompt, summary, addresses, needs, openAt, LAN, aboutTrusting };

  /* ---------- The mockup's controls ---------- */

  const group = addMock(
    "Bosh’s address (SEC5)",
    `<label>Scene <select id="mock-address">${SCENES.map(
      ([v, t]) => `<option value="${v}"${v === scene ? " selected" : ""}>${t}</option>`,
    ).join("")}</select></label>
    <a href="#settings/network/address">Settings → Network → Address</a>
    <a href="#settings/network">Settings → Network, its summary</a>
    <a href="away-check.html">The phone’s check page</a>
    <a href="away-check.html?scene=proxy">… through a proxy Bosh doesn’t trust</a>
    <a href="away-check.html?scene=proxy-silent">… through a trusted proxy that didn’t say where it is</a>
    <a href="#settings/network" data-mock-prompt="invite">“Watch away from home too?”: the first invitation outside</a>
    <a href="#settings/network" data-mock-prompt="quick">… the first Jellyfin app by Quick Connect</a>
    <a href="#settings/network" data-mock-prompt="phone">… the first sign-in from a phone at home</a>
    <hr><p class="mock-note">On this network, beside Bosh’s address (pick “Home only” above for the address alone):</p>
    <a href="#settings/users/invitations/new">Invite someone, then Make the invitation</a>
    <a href="#account/quick-connect">Account → Quick Connect</a>
    <a href="?http=1#title/film-1538251548">At http://, a film’s Download</a>
    <a href="?http=1#downloads">At http://, Downloads</a>
    <a href="signin.html?at=plain">At http://, the sign-in page</a>
    <p class="mock-note">At http://, passkeys in Account → Sign-in: the “This browser’s address” control in the sign-in mock group.</p>
    <p class="mock-note">The proxy Bosh doesn’t trust (N3) is Reverse proxies’ “The suggestion” scene.</p>`,
  );
  group.querySelector("#mock-address").onchange = (e) => {
    const u = new URL(location.href);
    u.searchParams.set("address", e.target.value);
    // Reverse proxies follows this scene.
    u.searchParams.delete("proxies");
    u.hash = "#settings/network/address";
    location.href = u.href;
  };
  group.querySelectorAll("[data-mock-prompt]").forEach((b) => {
    b.onclick = () => setTimeout(() => prompt(b.dataset.mockPrompt), 50);
  });
})();
