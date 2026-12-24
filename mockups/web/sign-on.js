// Single sign-on (SSO1's design, for SSO2–SSO4; accounts.md#single-sign-on):
// Settings → Users → Sign-in, with the one provider and Tailscale; the links
// on an account's page; Account → Sign-in's links and an account with no
// password; and confirming for administration through the provider.
// Loaded after users.js, before account.js, which draws Account → Sign-in
// from what this keeps.
(() => {
  const A = window.boshAdmin,
    H = window.boshHousehold;
  const { svg } = A,
    esc = escapeText;
  const { accounts, mainOf, accountOf } = H;
  const view = document.querySelector("main");
  A.P.enter ||= "M14 4h5v16h-5M3 12h11M10 8l4 4-4 4";
  A.P.tailnet ||=
    "M12 3.5a2 2 0 1 0 0 4a2 2 0 0 0 0-4zM5.5 16.5a2 2 0 1 0 0 4a2 2 0 0 0 0-4zM18.5 16.5a2 2 0 1 0 0 4a2 2 0 0 0 0-4zM12 7.5v4.5M12 12l-5 4.8M12 12l5 4.8";
  A.P.link ||= "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1";
  A.P.shield ||= "M12 3l7.5 3v5.5c0 4.5-3.2 8.2-7.5 9.5-4.3-1.3-7.5-5-7.5-9.5V6z";
  A.P.copy ||= "M9 9h11v11H9zM5 15H4V4h11v1";

  const SO = {
    // The provider: none | working | unreachable | refused (its client id or secret) | off
    provider: "working",
    // Set by the server's environment: "" | set | issuer (another than the one linked accounts use) | address (Bosh has none)
    env: "",
    name: "Authentik",
    issuer: "https://auth.example.com/application/o/bosh/",
    client: "bosh",
    address: "https://bosh.example.com",
    checked: "2026-11-24T19:58",
    // Automatic accounts: "off" (the default), "anyone" the provider signs in, or people in a "group".
    auto: "group",
    autoRating: "12",
    autoAgeN: "12",
    group: "bosh-users",
    autoLibs: "all",
    autoAge: "none",
    autoHome: false,
    admins: "bosh-admins",
    endSession: false,
    tried: false, // a try's answer, shown until Done
    // Tailscale on the server's computer: missing | off | on
    ts: "on",
    tsAddress: "http://bosh-nas.example.ts.net:2674",
    // Who is linked, by account: the provider's name for them, Tailscale's user, whether there's a password.
    links: {
      simon: { sso: "simon", ssoSince: "2026-11-02T20:10", ts: "", password: true },
      jordan: { sso: "jordan", ssoSince: "2026-11-03T09:30", ts: "jordan@example.com", password: true },
      priya: { sso: "priya", ssoSince: "2026-11-05T18:02", ts: "priya@example.com", password: false },
      grandad: { sso: "", ts: "", password: true },
      marcus: { sso: "", ts: "", password: true },
    },
    // This browser, for Account → Sign-in: on the tailnet as Simon's Tailscale user, or not.
    tailnet: "on", // on | away | tagged
    tailnetUser: "simon@example.com",
    linkOutcome: "ok", // ok | taken: the provider's account is another's here
    // Confirming for administration through the provider: same | other (someone else came back) | down
    confirmOutcome: "same",
    form: null, // the provider's form after Check and save: what refused it (refusal)
    flash: "",
  };
  if (sampleProfiles.joined)
    SO.links.joined = {
      sso: joinedAs.method === "sso" ? joinedAs.sign : "",
      ssoSince: "2026-11-24T10:00",
      ts: joinedAs.method === "ts" ? "sam@example.com" : "",
      password: joinedAs.method !== "sso",
    };
  const linksOf = (id) => (SO.links[id] ||= { sso: "", ts: "", password: true });
  const isOwner = () => window.boshUsers.U.owner && mock.profile.id === "simon";
  const ownerName = () => mainOf(accounts[0]).name;
  const live = () => SO.provider !== "none";
  // Disabled accounts count: they keep their links.
  const linkedCount = (k) => accounts.filter((a) => linksOf(a.id)[k]).length;
  const count = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
  // Accounts with no password: an issuer change or removing the provider leaves them to Tailscale, or nothing.
  const noPasswordAccounts = () => accounts.filter((a) => linksOf(a.id).sso && !linksOf(a.id).password);
  // Of those, disabled ones too, the ones that sign in only through the provider: with no passkey or Tailscale
  // link to fall back on.
  const onlyThrough = () =>
    noPasswordAccounts().filter((a) => !window.boshSafety.hasPasskey(a) && !(SO.ts === "on" && linksOf(a.id).ts));
  const names = (list) => {
    const n = list.map((a) => esc(mainOf(a).name));
    return n.length < 2 ? n.join("") : `${n.slice(0, -1).join(", ")} and ${n.at(-1)}`;
  };
  // Unlinking offers to sign out the browsers that link signed in (the mock: 2 of them).
  const endSessions = (whose) =>
    whose === "your"
      ? `<label class="check-row"><input type="checkbox" id="unlink-out"><span><strong>Also sign out the 2 other browsers it signed in</strong><small>This one stays signed in.</small></span></label>`
      : `<label class="check-row"><input type="checkbox" id="unlink-out"><span><strong>Also sign out the 2 browsers it signed in</strong><small>Otherwise they stay signed in to ${whose} account.</small></span></label>`;
  const redirect = (address = SO.address) => `${address.replace(/\/+$/, "")}/api/v1/auth/sso/callback`;
  const sw = (id, label, on, hint, disabled) =>
    `<div class="switch-row"><label class="switch" for="${id}"><input type="checkbox" role="switch" id="${id}"${on ? " checked" : ""}${disabled ? " disabled" : ""} aria-describedby="${id}-hint"><span class="track" aria-hidden="true"></span><span class="switch-label">${label}</span></label><p class="hint" id="${id}-hint">${hint}</p></div>`;
  const flash = () => {
    const f = SO.flash;
    SO.flash = "";
    return f ? `<p class="notice done flash" role="status">${svg("check")}<span>${f}</span></p>` : "";
  };

  /* ---------- Settings → Users → Sign-in ---------- */

  // What a New accounts option adds, under its own radio, while it's the one chosen: Anyone's
  // confirming until it's saved, and a group's name. A group typed before is kept for coming back to.
  function optionMore(v, chosen, owner) {
    if (v !== chosen) return "";
    if (v === "anyone" && SO.autoPick === "anyone")
      return `<div class="notice trouble so-more so-anyone-ask" role="group" aria-labelledby="so-anyone-q">${svg("alert")}<div><p id="so-anyone-q">Turn this on only if ${esc(possessive(SO.name))} access rules already limit who reaches Bosh. With open sign-up there, anyone could make themselves an account here.</p>
          <div class="row-actions"><button type="button" class="btn primary" data-so-anyone>Make accounts for anyone</button><button type="button" class="btn quiet" data-so-anyone-cancel>Cancel</button></div></div></div>`;
    if (v === "group")
      return `<div class="field so-more so-group"><label for="so-group">Group</label><input id="so-group" class="mono" value="${esc(SO.group)}" autocomplete="off" spellcheck="false" autocapitalize="none" aria-describedby="so-group-hint"${owner ? "" : " readonly"}><p class="hint" id="so-group-hint">As ${esc(SO.name)} names it in the groups it sends. Try a sign-in to see them.</p></div>`;
    return "";
  }

  function providerSection() {
    const owner = isOwner(),
      p = SO.provider;
    const pill = {
      working: '<span class="pill ok">Working</span>',
      unreachable: '<span class="pill bad">Can’t reach it</span>',
      refused: '<span class="pill bad">Not working</span>',
      unsuitable: '<span class="pill bad">Not working</span>',
      off: '<span class="pill">Off</span>',
    }[p];
    if (p === "none")
      return `<section class="pb-section so-sec" aria-labelledby="so-h"><div class="pb-head"><h2 id="so-h">Single sign-on</h2></div>
        <p class="area-sub">Let people sign in with an account they have on your own identity provider.</p>
        ${owner ? `<a class="btn primary" href="#settings/users/sign-in/provider">${svg("plus")}Set up single sign-on…</a>` : `<p class="hint">Only ${esc(ownerName())}, the owner, sets it up.</p>`}</section>`;
    const stuck = onlyThrough();
    const trouble = {
      unreachable: `<div class="notice problem so-trouble">${svg("alert")}<div><p><strong>Bosh couldn't reach ${esc(SO.name)}</strong> 3 minutes ago: the connection to auth.example.com timed out. Until it can, ${esc(possessive(SO.name))} button doesn't sign anyone in.</p>
          <p>Check that:</p><ul><li>the issuer address opens from the server's computer (in Docker, from inside the container);</li><li>${esc(SO.name)} is running;</li><li>its certificate is valid for that address.</li></ul>
          ${owner ? '<button type="button" class="btn secondary" data-so-check>Check again</button>' : ""}</div></div>`,
      refused: `<div class="notice problem so-trouble">${svg("alert")}<div><p><strong>${esc(SO.name)} turned down Bosh's client id or secret</strong> at a sign-in 20 minutes ago, so nobody could sign in with it.</p>
          <p>Check that:</p><ul><li>the client id and secret are the ones ${esc(SO.name)} gives for Bosh${SO.env ? "" : " (Change… to enter them again)"};</li><li>${esc(possessive(SO.name))} application for Bosh has the redirect address below.</li></ul>
          ${owner && !SO.env ? '<a class="btn secondary" href="#settings/users/sign-in/provider">Change…</a>' : ""}</div></div>`,
      unsuitable: `<div class="notice problem so-trouble">${svg("alert")}<div><p><strong>${esc(SO.name)} doesn't offer what Bosh needs</strong>, so nobody can sign in with it (3 minutes ago).</p>
          <p>Its application for Bosh must allow the authorization code flow with PKCE (S256). The server's log says what's missing.</p>
          ${owner ? '<button type="button" class="btn secondary" data-so-check>Check again</button>' : ""}</div></div>`,
      off: stuck.length
        ? `<div class="notice trouble so-trouble">${svg("alert")}<div><p><strong>${names(stuck)} ${stuck.length === 1 ? "has" : "have"} no password</strong>, so can't sign in until it's on again, or until ${stuck.length === 1 ? "they have" : "each has"} one.</p></div></div>`
        : "",
    }[p];
    const left = SO.env === "issuer" ? onlyThrough().filter((a) => !a.disabled) : [];
    const env = {
      issuer:
        left.length &&
        `<div class="notice trouble so-trouble">${svg("alert")}<div><p><strong>${names(left)} can't sign in: they have no password, and the provider they're linked through isn't used now.</strong></p>
          <p>${left.length === 1 ? "Set a password on their account, or use that provider again: their link is kept." : "Set one on each of their accounts, or use that provider again: their links are kept."}</p></div></div>`,
      address: `<div class="notice trouble so-trouble">${svg("alert")}<div><p><strong>Nobody can sign in with ${esc(SO.name)} until Bosh has an address.</strong> ${esc(SO.name)} sends people back to it.</p>
          ${owner ? `<a class="btn secondary" href="#settings/network/address">Set Bosh's address…</a>` : ""}</div></div>`,
    }[SO.env];
    const chosen = SO.autoPick || SO.auto;
    return `<section class="pb-section so-sec" aria-labelledby="so-h">
        <div class="pb-head"><h2 id="so-h">Single sign-on</h2>${pill}${SO.auto === "anyone" ? '<span class="pill">Accounts for anyone</span>' : ""}<span class="saved-note" id="saved-so" hidden>${svg("check")}Saved</span></div>
        ${trouble || ""}${env || ""}
        <dl class="facts so-facts">
          <div><dt>Button</dt><dd><span class="so-preview" aria-hidden="true">${svg("enter")}<span>Sign in with ${esc(SO.name)}</span></span><span class="adm-sr">Sign in with ${esc(SO.name)}</span></dd></div>
          <div><dt>Issuer</dt><dd class="mono so-wrap">${esc(SO.issuer)}</dd></div>
          <div><dt>Client id</dt><dd class="mono">${esc(SO.client)}</dd></div>
          <div><dt>Client secret</dt><dd>${SO.env ? "Set" : "Kept with the server's keys"}</dd></div>
          ${SO.env === "address" ? "" : `<div><dt>Redirect address</dt><dd class="mono so-wrap">${esc(redirect())}</dd></div>`}
          <div><dt>Linked</dt><dd>${["issuer", "address"].includes(SO.env) ? "0 accounts" : `${count(linkedCount("sso"), "account")}${noPasswordAccounts().length ? `, ${noPasswordAccounts().length} with no password` : ""}`}</dd></div>
          ${p === "working" ? `<div><dt>Last answered</dt><dd>${A.cap(A.when(SO.checked))}</dd></div>` : ""}
        </dl>
        ${SO.env ? `<p class="rp-locked">${svg("lock")}<span>Set by the <span class="mono">BOSH_OIDC_…</span> variables in the server’s environment.</span></p>` : ""}
        ${
          owner
            ? `<div class="row-actions">${p === "off" || SO.env === "address" ? "" : '<button type="button" class="btn secondary" data-so-try>Try a sign-in</button>'}${SO.env ? "" : '<a class="btn secondary" href="#settings/users/sign-in/provider">Change…</a><button type="button" class="btn quiet danger" data-so-remove>Remove…</button>'}</div>`
            : `<p class="hint">Only ${esc(ownerName())}, the owner, changes how people sign in.</p>`
        }
        ${SO.tried ? tried() : ""}
        ${sw("so-on", `Sign in with ${esc(SO.name)}`, p !== "off", "Its button is on the sign-in page, above the name and password. Turned off, links are kept.", !owner)}
      </section>
      <section class="pb-section so-sec" aria-labelledby="so-new-h">
        <div class="pb-head"><h2 id="so-new-h">New accounts</h2><span class="saved-note" id="saved-so-new" hidden>${svg("check")}Saved</span></div>
        <fieldset class="choice so-who"><legend>Make an account at a first sign-in for</legend>
          ${[
            ["off", "Nobody", "People join by invitation, and link their account themselves."],
            [
              "anyone",
              `Anyone ${esc(SO.name)} signs in`,
              `${esc(possessive(SO.name))} access rules decide who reaches Bosh.`,
            ],
            ["group", "People in a group", "Others join by invitation."],
          ]
            .map(
              ([v, t, small]) =>
                `<label><input type="radio" name="so-auto" value="${v}"${chosen === v ? " checked" : ""}${owner ? "" : " disabled"}><span>${t}<small>${small}</small></span></label>${optionMore(v, chosen, owner)}`,
            )
            .join("")}</fieldset>
        ${
          chosen !== "off"
            ? `<div class="so-auto" role="group" aria-labelledby="so-start-h"><h3 class="so-start" id="so-start-h">${chosen === "anyone" ? `Accounts made for anyone ${esc(SO.name)} signs in` : `Accounts made for people in <span class="mono">${esc(SO.group || "the group")}</span>`} start as members, with:</h3>
          <fieldset class="choice"><legend>Libraries</legend>
            <label><input type="radio" name="so-libs" value="all"${SO.autoLibs === "all" ? " checked" : ""}${owner ? "" : " disabled"}><span>Every library<small>And new ones as they're added</small></span></label>
            <label><input type="radio" name="so-libs" value="some"${SO.autoLibs === "some" ? " checked" : ""}${owner ? "" : " disabled"}><span>Only these</span></label>
            ${SO.autoLibs === "some" ? `<ul class="lim-lib-list">${serverSample.libraries.map((l, i) => `<li><label><input type="checkbox"${i < 2 ? " checked" : ""}${owner ? "" : " disabled"}><span>${esc(l.name)}</span></label></li>`).join("")}</ul>` : ""}</fieldset>
          <fieldset class="seg"><legend>Age limit</legend><div class="seg-track">${[
            ["none", "No limit"],
            ["rating", "A rating"],
            ["age", "An age"],
          ]
            .map(
              ([v, t]) =>
                `<label><input type="radio" name="so-age" value="${v}"${SO.autoAge === v ? " checked" : ""}${owner ? "" : " disabled"}><span>${t}</span></label>`,
            )
            .join("")}</div></fieldset>
          ${SO.autoAge === "rating" ? `<div class="field"><label for="so-rating">Rated up to</label><select id="so-rating"${owner ? "" : " disabled"}>${["U", "PG", "12", "15", "18"].map((r) => `<option${r === SO.autoRating ? " selected" : ""}>${r}</option>`).join("")}</select></div>` : ""}
          ${SO.autoAge === "age" ? `<div class="field"><label for="so-age-n">Suitable for ages up to</label><input id="so-age-n" type="number" inputmode="numeric" min="1" max="17" value="${esc(SO.autoAgeN)}"${owner ? "" : " readonly"}></div>` : ""}
          ${sw("so-home", "Lives here", SO.autoHome, "Can cast to the TVs and speakers on the home network.", !owner)}
          <p class="hint">Labels, a birthday and anything else are set on each account once it's made. An account already here is never matched by name or email.</p>
        </div>`
            : ""
        }
      </section>
      <section class="pb-section so-sec" aria-labelledby="so-adm-h">
        <div class="pb-head"><h2 id="so-adm-h">Administrators</h2><span class="saved-note" id="saved-so-adm" hidden>${svg("check")}Saved</span></div>
        <div class="field"><label for="so-admins">Administrators' group <span class="optional">(optional)</span></label><input id="so-admins" class="mono" value="${esc(SO.admins)}" autocomplete="off" spellcheck="false" autocapitalize="none" aria-describedby="so-admins-hint"${owner ? "" : " readonly"}>
          <p class="hint" id="so-admins-hint">Anyone in it is an administrator while ${esc(SO.name)} says so, checked each time it signs them in, and confirms it's them through ${esc(SO.name)}. ${esc(ownerName())} stays the owner either way.</p></div>
      </section>
      <section class="pb-section so-sec" aria-labelledby="so-out-h">
        <div class="pb-head"><h2 id="so-out-h">Signing out</h2><span class="saved-note" id="saved-so-out" hidden>${svg("check")}Saved</span></div>
        ${sw("so-end", `Sign out of ${esc(SO.name)} too`, SO.endSession, SO.endSession ? `Signing out of Bosh also signs that browser out of ${esc(SO.name)}.` : `Signing out of Bosh leaves that browser signed in to ${esc(SO.name)}.`, !owner)}
      </section>`;
  }

  // What the provider said at a try: nothing is linked or made, so the group names can be checked.
  function tried() {
    return `<div class="so-tried" role="region" aria-labelledby="so-tried-h" tabindex="-1">
        <h3 id="so-tried-h">${svg("check")}${esc(SO.name)} signed in simon</h3>
        <dl class="facts">
          <div><dt>Its id for them</dt><dd class="mono">8c2f41d0-77b3-4c4e-9a51-0e6d3f2b9a17</dd></div>
          <div><dt>Name</dt><dd>simon</dd></div>
          <div><dt>Groups</dt><dd class="so-groups"><span class="mono">bosh-users</span><span class="mono">bosh-admins</span><span class="mono">family</span></dd></div>
          <div><dt>Second factor</dt><dd>Used</dd></div>
          <div><dt>Here</dt><dd>Linked to ${esc(possessive(ownerName()))} account. In <span class="mono">${esc(SO.admins)}</span>, so an administrator; the owner either way.</dd></div>
        </dl>
        <p class="hint">A try signs nobody in, and links and makes nothing.</p>
        <button type="button" class="btn secondary" data-so-tried-done>Done</button></div>`;
  }

  function tailscaleSection() {
    const owner = isOwner();
    if (SO.ts === "missing")
      return `<section class="pb-section so-sec" aria-labelledby="so-ts-h"><div class="pb-head"><h2 id="so-ts-h">Tailscale</h2></div>
        <p class="area-sub">With Tailscale on the server's computer, browsers on your tailnet can sign in as their Tailscale user. Bosh can't reach it now.</p>
        <details class="so-how"><summary>How to connect Tailscale${svg("down", "chev")}</summary>
          <p>Run Tailscale on the server's computer. In Docker, mount its socket's folder into the container (<span class="mono">/var/run/tailscale</span>) and use the host's network, or run Tailscale in the container's network.</p>
          ${owner ? '<button type="button" class="btn secondary" data-ts-check>Check again</button>' : ""}</details></section>`;
    const on = SO.ts === "on";
    return `<section class="pb-section so-sec" aria-labelledby="so-ts-h">
        <div class="pb-head"><h2 id="so-ts-h">Tailscale</h2>${on ? '<span class="pill ok">On</span>' : '<span class="pill">Off</span>'}<span class="saved-note" id="saved-so-ts" hidden>${svg("check")}Saved</span></div>
        <dl class="facts">
          <div><dt>Tailnet</dt><dd>example.ts.net</dd></div>
          <div><dt>Its tailnet address</dt><dd class="mono so-wrap">${esc(SO.tsAddress)}</dd></div>
          ${on ? `<div><dt>Linked</dt><dd>${count(linkedCount("ts"), "account")}</dd></div>` : ""}
        </dl>
        ${sw("so-ts-on", "Sign in with Tailscale", on, "For a browser that opens Bosh at its tailnet address, on a device that's a person's. Tagged and shared-in devices, Funnel and proxies never sign in this way: tag any device that forwards traffic to Bosh.", !owner)}
      </section>`;
  }

  function settingsPage() {
    return `${flash()}${providerSection()}${tailscaleSection()}`;
  }

  /* ---------- Setting the provider up, or changing it ---------- */

  // An HTTP address with no sign-in, query or fragment, as the server takes for itself and an issuer.
  const plainAddress = (address) => {
    const url = URL.parse(address);
    return /^https?:$/.test(url?.protocol) && !url.username && !url.password && !/[?#]/.test(address);
  };
  const printable = (text) => text !== "" && !/\p{Cc}/u.test(text);
  // An issuer or client id: 2048 bytes at most.
  const credential = (text) => printable(text) && new TextEncoder().encode(text).length <= 2048;
  // HTTP is only for a private address. The mock can't look a name up, so it goes by the names home
  // networks and tailnets use.
  const secure = (issuer) => {
    const { protocol, hostname } = new URL(issuer);
    return (
      protocol === "https:" ||
      /^(10|127|169\.254|192\.168|172\.(1[6-9]|2\d|3[01])|100\.(6[4-9]|[7-9]\d|1[01]\d|12[0-7]))\.[\d.]+$/.test(
        hostname,
      ) ||
      /^\[(::1|f[cd]..:.*|fe80:.*)\]$/.test(hostname) ||
      /^[^.[]+$|\.(local|localhost|lan|home|internal|home\.arpa|ts\.net)$/.test(hostname)
    );
  };
  // What the server refuses, in the order it checks: the field its error is on, and what it says.
  // The mock: an issuer with "old" in it answers as another; with "unreachable", doesn't answer.
  function refusal({ name, address, issuer, client, secret }, newIssuer) {
    if (!printable(name) || [...name].length > 64)
      return ["so-name", "A name needs 1 to 64 characters, none of them unprintable."];
    if (!plainAddress(address))
      return ["so-address", "Enter this server's address as people open it, starting with http:// or https://."];
    if (!credential(issuer) || !plainAddress(issuer))
      return ["so-issuer", "The issuer can't be used. Check it and try again."];
    if (!credential(client)) return ["so-client", "The client id can't be used. Check it and try again."];
    if (!secure(issuer)) return ["so-issuer", "The provider must be reached over HTTPS, or HTTP on a private address."];
    if (/unreachable/.test(issuer))
      return [
        "so-issuer",
        "The provider can't be reached. Check that its address opens from the server's computer, and that it's running.",
      ];
    if (/old/.test(issuer)) return ["so-issuer", "The provider answers as another issuer. Check the issuer's address."];
    if (newIssuer && !secret)
      return [
        "so-secret",
        "Enter the client secret for the new issuer. The old one is never sent to another provider.",
      ];
    return null;
  }

  function providerForm() {
    const fresh = SO.provider === "none",
      [wrong, words] = SO.form || [],
      d = SO.draft || {};
    // A field's hint and error, as its input names them, and the error under the hint.
    const described = (id, hint = true) => {
      const ids = [hint && `${id}-hint`, wrong === id && `${id}-error`].filter(Boolean).join(" ");
      return `${ids && ` aria-describedby="${ids}"`}${wrong === id ? ' aria-invalid="true"' : ""}`;
    };
    const error = (id) => (wrong === id ? `<p class="field-error" id="${id}-error">${svg("alert")}${words}</p>` : "");
    const linked = linkedCount("sso"),
      nopw = noPasswordAccounts();
    const val = (k, saved) => esc(d[k] ?? (fresh ? "" : saved));
    return `<form class="so-form" id="so-form" novalidate>
        <fieldset class="so-step"><legend>At ${fresh ? "your provider" : esc(SO.name)}</legend>
          <p class="area-sub">Add Bosh as an OpenID Connect application, with the redirect address below. Have it send the person's groups.</p>
          <div class="field"><label for="so-address">This server's address</label><input id="so-address" class="mono" value="${esc(d.address ?? SO.address)}" autocomplete="off" spellcheck="false" autocapitalize="none"${described("so-address")}><p class="hint" id="so-address-hint">The address people sign in through with the provider, whichever one they opened Bosh at.</p>${error("so-address")}</div>
          <div class="field"><label for="so-redirect">Redirect address</label><div class="copy-row"><input id="so-redirect" class="mono" readonly value="${esc(redirect(d.address))}"><button type="button" class="btn secondary" data-copy="so-redirect">${svg("copy")}Copy</button></div>
            <p class="hint copy-said" id="copy-said" role="status"></p></div>
        </fieldset>
        <fieldset class="so-step"><legend>From ${fresh ? "your provider" : esc(SO.name)}</legend>
          <div class="field"><label for="so-issuer">Issuer address</label><input id="so-issuer" class="mono" value="${val("issuer", SO.issuer)}" autocomplete="off" spellcheck="false" autocapitalize="none"${described("so-issuer")}>
            <p class="hint" id="so-issuer-hint">${fresh || !linked ? "HTTPS, or HTTP on your own network." : `HTTPS, or HTTP on your own network. Another issuer is another provider: changing it unlinks the ${count(linked, "account")} linked now${nopw.length ? `, and ${names(nopw)} ${nopw.length === 1 ? "has" : "have"} no password to sign in with` : ""}.`}</p>${error("so-issuer")}</div>
          <div class="field"><label for="so-client">Client id</label><input id="so-client" class="mono" value="${val("client", SO.client)}" autocomplete="off" spellcheck="false" autocapitalize="none"${described("so-client", false)}>${error("so-client")}</div>
          <div class="field"><label for="so-secret">${fresh ? "Client secret" : "New client secret"}${fresh ? "" : ' <span class="optional">(optional)</span>'}</label><div class="control"><input id="so-secret" type="password" class="mono has-toggle" value="${val("secret", "")}" autocomplete="off" spellcheck="false" autocapitalize="none"${described("so-secret", !fresh)}><button type="button" class="reveal" aria-pressed="false" aria-controls="so-secret">Show</button></div>${fresh ? "" : '<p class="hint" id="so-secret-hint">Empty keeps the saved one, which Bosh never shows.</p>'}${error("so-secret")}</div>
        </fieldset>
        <fieldset class="so-step"><legend>On the sign-in page</legend>
          <div class="field"><label for="so-name">Provider's name</label><input id="so-name" value="${val("name", SO.name)}" placeholder="Your provider" autocomplete="off"${described("so-name")}><p class="hint" id="so-name-hint">On its button: <span class="so-preview">${svg("enter")}<span>Sign in with <span id="so-name-preview">${esc((d.name ?? (fresh ? "" : SO.name)) || "your provider")}</span></span></span></p>
            ${error("so-name")}</div>
        </fieldset>
        <div class="form-actions"><button class="btn primary">Check and save</button><a class="btn quiet" href="#settings/users/sign-in">Cancel</a></div>
      </form>`;
  }

  /* ---------- An account's page in Settings → Users ---------- */

  // The facts under "Signing in": the password, the provider's link and Tailscale's.
  function accountFacts(a) {
    const l = linksOf(a.id);
    // An administrator unlinks one (a lost phone's Tailscale user, a provider account that's gone), but
    // never the provider's link of an account with no password. Tailscale never counts as a way in.
    const last = (k) => k === "sso" && !l.password;
    const unlink = (k, what) =>
      a.disabled || last(k)
        ? ""
        : `<button type="button" class="btn quiet small" data-admin-unlink="${a.id}:${k}" aria-label="Unlink ${esc(what)} from ${esc(possessive(mainOf(a).name))} account">Unlink…</button>`;
    return `${live() ? `<div><dt>${esc(SO.name)}</dt><dd>${l.sso && SO.env !== "issuer" ? `Linked as <span class="mono">${esc(l.sso)}</span>${unlink("sso", SO.name)}` : "Not linked"}</dd></div>` : ""}
      ${SO.ts === "on" ? `<div><dt>Tailscale</dt><dd>${l.ts ? `Linked to <span class="mono">${esc(l.ts)}</span>${unlink("ts", l.ts)}` : "Not linked"}</dd></div>` : ""}`;
  }
  const hasPassword = (a) => linksOf(a.id).password;
  // The provider signs them in with no password; not while it's off, nor through another issuer than theirs.
  const through = (a) =>
    !hasPassword(a) && live() && SO.provider !== "off" && SO.env !== "issuer" && Boolean(linksOf(a.id).sso);

  /* ---------- Account → Sign-in ---------- */

  // The sections for the person's own account, after Password and Two-step.
  function accountSections(a) {
    const l = linksOf(a.id);
    const only = !l.password;
    let out = "";
    if (live() && SO.provider !== "off")
      out += `<section class="pb-section so-acc" aria-labelledby="si-sso-h">
        <div class="pb-head"><h2 id="si-sso-h">${esc(SO.name)}</h2>${l.sso ? '<span class="pill ok">Linked</span>' : ""}</div>
        ${SO.linkOutcome === "taken" && !l.sso ? `<div class="notice problem">${svg("alert")}<p>That ${esc(SO.name)} account, <span class="mono">sam</span>, is already linked to another account here, so it wasn't linked to yours.</p></div>` : ""}
        ${
          l.sso
            ? `<p class="area-sub">Linked as <span class="mono">${esc(l.sso)}</span> ${A.when(l.ssoSince)}. Sign in with ${esc(possessive(SO.name))} button on the sign-in page.</p>
          <button type="button" class="btn secondary" data-sso-unlink${only ? ' aria-disabled="true" aria-describedby="si-sso-only"' : ""}>Unlink…</button>
          ${only ? `<p class="hint" id="si-sso-only">It's your only way to sign in. Set a password before unlinking it.</p>` : ""}`
            : SO.away
              ? `<p class="area-sub">To link your ${esc(SO.name)} account, open Bosh at <span class="mono so-wrap">${esc(SO.address)}</span>.</p>`
              : `<p class="area-sub">Sign in with your ${esc(SO.name)} account, as well as your password.</p>
          <button type="button" class="btn secondary" data-sso-link>${svg("link")}${SO.linkOutcome === "taken" ? `Link another ${esc(SO.name)} account…` : `Link ${esc(SO.name)}…`}</button>`
        }
      </section>`;
    if (SO.ts === "on") {
      const here =
        SO.tailnet === "on"
          ? `<p class="area-sub">This device is signed in to Tailscale as <span class="mono">${esc(SO.tailnetUser)}</span>.</p>
          <button type="button" class="btn secondary" data-ts-link aria-describedby="si-ts-hint">${svg("link")}Link ${esc(SO.tailnetUser)}…</button>
          <p class="hint" id="si-ts-hint">Then any browser on a device signed in to Tailscale as that user can sign in as you.</p>`
          : SO.tailnet === "tagged"
            ? `<p class="area-sub">This device is tagged in Tailscale, so it has no user to link. Link from your own phone or computer.</p>`
            : `<p class="area-sub">To link your Tailscale user, open Bosh at <span class="mono so-wrap">${esc(SO.tsAddress)}</span> on a device signed in to Tailscale.</p>`;
      out += `<section class="pb-section so-acc" aria-labelledby="si-ts-h">
        <div class="pb-head"><h2 id="si-ts-h">Tailscale</h2>${l.ts ? '<span class="pill ok">Linked</span>' : ""}</div>
        ${
          l.ts
            ? `<p class="area-sub">Linked to <span class="mono">${esc(l.ts)}</span>. Any browser on a device signed in to Tailscale as that user can sign in as you.</p>
          <button type="button" class="btn secondary" data-ts-unlink>Unlink…</button>`
            : here
        }
      </section>`;
    }
    return out;
  }
  // The Password section of an account with none.
  function noPassword() {
    return `<section class="pb-section so-acc" aria-labelledby="si-pw-h">
        <div class="pb-head"><h2 id="si-pw-h">Password</h2><span class="pill">None</span></div>
        <p class="area-sub">You sign in with ${esc(SO.name)}${SO.provider === "off" ? ", which is turned off for now" : ""}. For a Jellyfin app, use <a href="#account/quick-connect">Quick Connect</a> or an <a href="#account/apps">app password</a>.</p>
        <button type="button" class="btn secondary" data-pw-set>Set a password…</button>
      </section>`;
  }

  // Asking the person to sign in again through the provider, before a change to sign-in.
  function providerAsk(title, line, action, done, { danger = false, extra = "" } = {}) {
    A.openDialog(
      `<h2 id="adm-dialog-title">${title}</h2><div class="dialog-lede"><p>${line}</p></div>${extra}
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button type="button" class="btn ${danger ? "danger-fill" : "primary"}" data-so-go>${svg("enter")}${action}</button></div>`,
      false,
    );
    const D = A.dialogEl();
    D.querySelector("[data-so-go]").focus();
    D.onclick = (e) => {
      const go = e.target.closest("[data-so-go]");
      if (!go || go.getAttribute("aria-disabled") === "true") return;
      go.setAttribute("aria-disabled", "true");
      go.innerHTML = `${svg("busy", "spin")}Opening ${esc(SO.name)}…`;
      setTimeout(() => D.open && done(), 900);
    };
  }

  // Confirming it's this account, before a change to it: its password (and second step), or the
  // provider where it has none.
  function confirmAccount(a, title, line, action, done, { danger = false, extra = "" } = {}) {
    if (hasPassword(a)) return window.boshSafety.confirmAsk(title, line, action, done, danger, extra);
    providerAsk(
      title,
      `${line} ${esc(SO.name)} asks you to sign in again first.`,
      `Continue with ${esc(SO.name)}`,
      () => {
        A.closeDialog();
        done();
      },
      { danger, extra },
    );
  }

  /* ---------- Confirming for administration ---------- */

  // How the session's account confirms: "password", "both" (a password and the provider), or
  // "sso" (an account with no password, never the owner's, which keeps one).
  const C = { way: "password", error: "" };
  function confirmExtra(way = C.way) {
    if (way === "password" || (way === "both" && (!live() || SO.provider === "off"))) return "";
    const err = {
      other: `${esc(SO.name)} signed in sam, not ${way === "sso" ? "jordan" : "simon"}, so nothing was confirmed. Sign in again as ${way === "sso" ? "jordan" : "simon"}: ${esc(SO.name)} asks which account.`,
      down: `${esc(SO.name)} can't be reached right now.${way === "both" ? " Confirm with your password instead." : " Try again in a moment."}`,
    }[C.error];
    return {
      err,
      button: SO.away
        ? `<p class="hint" id="confirm-away">To confirm with ${esc(SO.name)}, open Bosh at <span class="mono so-wrap">${esc(SO.address)}</span>.</p>`
        : `<button type="button" class="btn ${way === "both" ? "secondary" : "primary"}" id="confirm-sso">${svg("enter")}Sign in again with ${esc(SO.name)}</button>`,
    };
  }
  function confirmPanel() {
    // With password sign-in off (sign-in-safety.js), an account with a password confirms here too.
    const way = C.way === "sso" ? "sso" : "pw-off";
    const x = confirmExtra(way);
    const passkey = window.boshSafety?.confirmPasskey() || "";
    return `<div class="confirm-wrap"><div class="confirm-panel" aria-labelledby="confirm-title">
      <span class="confirm-chip">${svg("lock")}</span>
      <h1 id="confirm-title" tabindex="-1">Confirm it's you</h1>
      <p class="lede">This changes the whole server, so ${passkey ? "Bosh asks you to confirm it's you" : `${esc(SO.name)} asks you to sign in again`}.</p>
      <p class="as">Signed in as <strong>${way === "sso" ? "jordan" : "simon"}</strong></p>
      <div class="notice problem" id="confirm-notice" role="alert">${x.err ? `${svg("alert")}<span>${x.err}</span>` : ""}</div>
      ${SO.away ? x.button : ""}<div class="actions">${SO.away ? "" : x.button}${passkey}<a class="btn quiet" href="#home">Cancel</a></div>
    </div></div>`;
  }

  window.boshSignOn = {
    SO,
    isOwner,
    C,
    linksOf,
    hasPassword,
    through,
    settingsPage,
    providerForm,
    accountFacts,
    accountSections,
    noPassword,
    confirmAccount,
    confirmExtra,
    confirmPanel,
  };

  /* ---------- Events ---------- */

  const rerender = (focus) => {
    route();
    if (focus) view.querySelector(focus)?.focus();
  };
  const savedMark = (id) => {
    const m = document.getElementById(id);
    if (m) m.hidden = false;
  };
  document.addEventListener("change", (e) => {
    const t = e.target;
    if (t.id === "so-on") {
      SO.provider = t.checked ? "working" : "off";
      // Password sign-in is off only while the provider can sign people in (sign-in-safety.js).
      const X = window.boshSafety;
      if (!t.checked && X && !X.K.passwords) {
        X.K.passwords = true;
        rerender("#so-on");
        savedMark("saved-so");
        return A.say(`Sign in with ${SO.name} off, so password sign-in is back on. Saved.`);
      }
      rerender("#so-on");
      savedMark("saved-so");
      return A.say(`Sign in with ${SO.name} ${t.checked ? "on" : "off"}. Saved.`);
    }
    if (t.name === "so-auto") {
      const v = t.value,
        save = () => {
          SO.auto = v;
          syncMock();
          rerender(`[name=so-auto][value=${v}]`);
          savedMark("saved-so-new");
          A.say("Saved.");
        };
      // Anyone waits for the owner to say yes, in place, so arrowing through the choices never stops on a dialog.
      SO.autoPick = v === "anyone" && SO.auto !== "anyone" ? "anyone" : "";
      if (SO.autoPick) return rerender("[name=so-auto][value=anyone]");
      return save();
    }
    if (t.name === "so-libs" || t.name === "so-age") {
      if (t.name === "so-libs") SO.autoLibs = t.value;
      else SO.autoAge = t.value;
      rerender(`[name=${t.name}][value=${t.value}]`);
      savedMark("saved-so-new");
      return A.say("Saved.");
    }
    if (t.id === "so-home") {
      SO.autoHome = t.checked;
      savedMark("saved-so-new");
      return A.say("Saved.");
    }
    if (t.id === "so-rating" || t.id === "so-age-n") {
      SO[t.id === "so-rating" ? "autoRating" : "autoAgeN"] = t.value;
      savedMark("saved-so-new");
      return A.say("Saved.");
    }
    if (t.id === "so-group" || t.id === "so-admins") {
      SO[t.id === "so-group" ? "group" : "admins"] = t.value.trim();
      savedMark(t.id === "so-group" ? "saved-so-new" : "saved-so-adm");
      return A.say("Saved.");
    }
    if (t.id === "so-end") {
      SO.endSession = t.checked;
      rerender("#so-end");
      savedMark("saved-so-out");
      return A.say("Saved.");
    }
    if (t.id === "so-ts-on") {
      SO.ts = t.checked ? "on" : "off";
      rerender("#so-ts-on");
      savedMark("saved-so-ts");
      return A.say(`Sign in with Tailscale ${t.checked ? "on" : "off"}. Saved.`);
    }
  });
  document.addEventListener("input", (e) => {
    if (e.target.id === "so-name") {
      const p = document.getElementById("so-name-preview");
      if (p) p.textContent = e.target.value.trim() || "your provider";
    }
    if (e.target.id === "so-address") {
      const r = document.getElementById("so-redirect");
      if (r) r.value = redirect(e.target.value.trim());
    }
  });
  // Leaving the form, by Cancel or any other way, drops what was typed and its error: popstate also
  // comes on the way back from search, and before the page is drawn again.
  addEventListener("popstate", () => {
    SO.form = null;
    SO.draft = null;
  });
  document.addEventListener("submit", (e) => {
    if (e.target.id !== "so-form") return;
    e.preventDefault();
    if (!isOwner()) return;
    const f = e.target,
      btn = f.querySelector(".btn.primary");
    if (btn.getAttribute("aria-disabled") === "true") return;
    const v = (id) => f.querySelector(id).value.trim();
    const fresh = SO.provider === "none";
    // Everything is checked first; then, if a new issuer unlinks people, it's asked, and agreeing checks and saves.
    const check = (agreed) => {
      const draft = (SO.draft = {
        address: v("#so-address"),
        issuer: v("#so-issuer"),
        client: v("#so-client"),
        secret: v("#so-secret"),
        name: v("#so-name"),
      });
      btn.setAttribute("aria-disabled", "true");
      btn.innerHTML = `${svg("busy", "spin")}Checking…`;
      setTimeout(() => save(draft, agreed), 900);
    };
    const save = (draft, agreed) => {
      // Left while it checked: stopped, so nothing is saved.
      if (!f.isConnected) return;
      const { name, client, issuer } = draft;
      const changed = !fresh && issuer.replace(/\/$/, "") !== SO.issuer.replace(/\/$/, "");
      SO.form = refusal(draft, changed);
      if (SO.form) return rerender(`#${SO.form[0]}`);
      if (changed && linkedCount("sso") > 0 && !agreed) {
        btn.removeAttribute("aria-disabled");
        btn.textContent = "Check and save";
        return askIssuer(() => check(true));
      }
      if (changed) Object.values(SO.links).forEach((l) => (l.sso = ""));
      Object.assign(SO, { name, address: draft.address.replace(/\/+$/, ""), issuer, client });
      SO.draft = null;
      SO.provider = "working";
      SO.checked = "2026-11-24T20:00";
      SO.flash = fresh
        ? `Saved. ${esc(SO.name)} answered, and its button is on the sign-in page. Try a sign-in to check the client id and secret.`
        : changed && agreed
          ? "Saved. Everyone linked before links again from their Account."
          : "Saved.";
      location.hash = "#settings/users/sign-in";
    };
    check(false);
  });
  // While it checks, the fields stay as they were sent.
  document.addEventListener("beforeinput", (e) => {
    if (e.target.closest?.("#so-form")?.querySelector(".btn.primary[aria-disabled=true]")) e.preventDefault();
  });
  // Before a new issuer unlinks people: how many, and who has no password to get back in with.
  function askIssuer(onConfirm) {
    const linked = linkedCount("sso"),
      nopw = noPasswordAccounts();
    A.askFirst({
      title: "Change the issuer?",
      body: `<p>Another issuer is another provider, so the ${count(linked, "account")} linked now ${linked === 1 ? "is unlinked, and" : "are unlinked, and each"} links again from their Account.</p>${nopw.length ? `<p><strong>${names(nopw)} ${nopw.length === 1 ? "has" : "have"} no password</strong>, so ${nopw.length === 1 ? "needs" : "each needs"} one set on their account to get back in.</p>` : ""}`,
      confirm: "Change it",
      onConfirm,
    });
  }
  document.addEventListener("click", (e) => {
    const t = e.target;
    if (t.closest("[data-so-anyone]")) {
      SO.auto = "anyone";
      SO.autoPick = "";
      syncMock();
      rerender("[name=so-auto][value=anyone]");
      savedMark("saved-so-new");
      return A.say("Saved. Anyone Authentik signs in gets an account.");
    }
    if (t.closest("[data-so-anyone-cancel]")) {
      SO.autoPick = "";
      return rerender(`[name=so-auto][value=${SO.auto}]`);
    }
    if (t.closest("[data-so-try]")) {
      const b = t.closest("[data-so-try]");
      b.setAttribute("aria-disabled", "true");
      b.innerHTML = `${svg("busy", "spin")}Opening ${esc(SO.name)}…`;
      setTimeout(() => {
        SO.tried = true;
        rerender(".so-tried");
      }, 900);
      return;
    }
    if (t.closest("[data-so-tried-done]")) {
      SO.tried = false;
      return rerender("[data-so-try]");
    }
    if (t.closest("[data-so-check]") || t.closest("[data-ts-check]")) {
      const b = t.closest("button");
      b.setAttribute("aria-disabled", "true");
      b.innerHTML = `${svg("busy", "spin")}Checking…`;
      setTimeout(() => {
        if (b.dataset.soCheck !== undefined) SO.provider = "working";
        else SO.ts = "off";
        rerender("h1");
      }, 900);
      return;
    }
    if (t.closest("[data-so-remove]")) {
      const stuck = onlyThrough();
      return A.askFirst({
        title: `Remove ${esc(SO.name)}?`,
        body: `<p>Its ${count(linkedCount("sso"), "linked account")} ${linkedCount("sso") === 1 ? "is" : "are"} unlinked, and the sign-in page loses its button. Setting it up again links nobody back.${window.boshSafety?.K.passwords === false ? " Password sign-in comes back on." : ""}</p>${stuck.length ? `<p><strong>${names(stuck)} ${stuck.length === 1 ? "has" : "have"} no password</strong>, so can't sign in until you set ${stuck.length === 1 ? "one" : "them one each"} on ${stuck.length === 1 ? "their account" : "their accounts"}.</p>` : ""}`,
        confirm: `Remove ${esc(SO.name)}`,
        onConfirm: () => {
          SO.provider = "none";
          if (window.boshSafety) window.boshSafety.K.passwords = true;
          SO.tried = false;
          Object.values(SO.links).forEach((l) => (l.sso = ""));
          SO.flash = `Removed. Nobody signs in with ${esc(SO.name)} now.`;
          rerender("h1");
        },
      });
    }
    const adminUnlink = t.closest("[data-admin-unlink]");
    if (adminUnlink) {
      const [id, k] = adminUnlink.dataset.adminUnlink.split(":");
      const who = mainOf(accountOf(id)).name,
        l = linksOf(id);
      return A.askFirst({
        title: `Unlink ${esc(k === "sso" ? SO.name : "Tailscale")}?`,
        body: `<p>${esc(who)} can't sign in with it any more, and can link it again from their Account.</p>${endSessions(id === (H.profiles[mock.profile.id]?.account || "simon") ? "your" : esc(possessive(who)))}`,
        confirm: "Unlink",
        danger: false,
        onConfirm: () => {
          const out = A.dialogEl().querySelector("#unlink-out")?.checked;
          l[k] = "";
          A.say(`Unlinked from ${possessive(who)} account.${out ? " Those 2 browsers are signed out." : ""}`);
          rerender("h1");
        },
      });
    }
    // Account → Sign-in
    const me = accountOf(H.profiles[mock.profile.id]?.account || "simon");
    if (!me) return;
    const l = linksOf(me.id);
    const ask = (title, line, action, done, extra) => confirmAccount(me, title, line, action, done, { extra });
    // Whether the dialog's "also sign out" was ticked, read when it's confirmed (a closed dialog keeps its form).
    const outTicked = () => !!A.dialogEl().querySelector("#unlink-out")?.checked;
    if (t.closest("[data-sso-link]")) {
      if (t.closest("[aria-disabled=true]")) return;
      return ask(
        `Link ${esc(SO.name)}?`,
        `Then ${esc(SO.name)} takes you to sign in there, and the account you sign in as is linked to yours.`,
        "Continue",
        () => {
          const b = view.querySelector("[data-sso-link]");
          if (b) b.innerHTML = `${svg("busy", "spin")}Opening ${esc(SO.name)}…`;
          setTimeout(() => {
            if (SO.linkOutcome === "taken") return rerender("[data-sso-link]");
            l.sso = me.sign.split(".")[0];
            l.ssoSince = "2026-11-24T20:00";
            window.boshAccount.flash(`Linked. You can sign in with ${esc(SO.name)} now.`);
            rerender("h1");
          }, 900);
        },
      );
    }
    if (t.closest("[data-sso-unlink]")) {
      if (t.closest("[aria-disabled=true]")) return;
      return ask(
        `Unlink ${esc(SO.name)}?`,
        `${esc(possessive(SO.name))} button won't sign you in any more.`,
        "Unlink",
        () => {
          l.sso = "";
          window.boshAccount.flash(
            `Unlinked.${outTicked() ? " The other browsers it signed in are signed out." : ""} Sign in with your password.`,
          );
          rerender("h1");
        },
        endSessions("your"),
      );
    }
    if (t.closest("[data-ts-link]"))
      return ask(
        `Link ${esc(SO.tailnetUser)}?`,
        `Any browser on a device signed in to Tailscale as ${esc(SO.tailnetUser)} can then sign in as you, with one click.`,
        "Link it",
        () => {
          l.ts = SO.tailnetUser;
          window.boshAccount.flash("Linked. This device offers to sign you in from now on.");
          rerender("h1");
        },
      );
    if (t.closest("[data-ts-unlink]")) {
      if (t.closest("[aria-disabled=true]")) return;
      return ask(
        "Unlink Tailscale?",
        "Devices on the tailnet won't offer to sign you in any more.",
        "Unlink",
        () => {
          l.ts = "";
          window.boshAccount.flash(`Unlinked.${outTicked() ? " The other browsers it signed in are signed out." : ""}`);
          rerender("h1");
        },
        endSessions("your"),
      );
    }
    if (t.closest("[data-pw-set]"))
      return providerAsk(
        "Set a password?",
        `A password signs you in here and in Jellyfin apps, as well as ${esc(SO.name)}. ${esc(SO.name)} asks you to sign in again first.`,
        `Continue with ${esc(SO.name)}`,
        () => window.boshAccount.newPassword(),
      );
    // Confirming for administration through the provider.
    const sso = t.closest("#confirm-sso");
    if (sso && sso.getAttribute("aria-disabled") !== "true") {
      sso.setAttribute("aria-disabled", "true");
      sso.innerHTML = `${svg("busy", "spin")}Opening ${esc(SO.name)}…`;
      setTimeout(() => {
        if (SO.confirmOutcome !== "same") {
          C.error = SO.confirmOutcome;
          route();
          view.querySelector("#confirm-title")?.focus();
          setTimeout(() => {
            const n = view.querySelector("#confirm-notice");
            if (n) n.innerHTML = n.innerHTML;
          }, 50);
          return;
        }
        C.error = "";
        mock.confirmed = true;
        A.say("Confirmed. Bosh won’t ask again for 4 hours.");
        route();
        view.querySelector("h1")?.focus();
      }, 900);
    }
  });

  /* ---------- The mockup's controls ---------- */

  const group = addMock(
    "Single sign-on (SSO1)",
    `
    <a href="#settings/users/sign-in">Settings → Users → Sign-in</a>
    <a href="#settings/users/sign-in/provider">Setting up or changing the provider</a>
    <label>The provider <select id="mock-so-provider">${[
      ["none", "Not set up"],
      ["working", "Set up and working"],
      ["unreachable", "Can't be reached"],
      ["refused", "Turned down the client"],
      ["unsuitable", "Lacks what Bosh needs"],
      ["off", "Turned off"],
    ]
      .map(([v, t]) => `<option value="${v}"${SO.provider === v ? " selected" : ""}>${t}</option>`)
      .join("")}</select></label>
    <label>Set by the environment <select id="mock-so-env"><option value="">No</option><option value="set">Yes</option><option value="issuer">Yes, another issuer than before</option><option value="address">Yes, and Bosh has no address</option></select></label>
    <label>Tailscale on the server <select id="mock-so-ts"><option value="missing">Can't be reached</option><option value="off">Reached, sign-in off</option><option value="on" selected>Sign-in on</option></select></label>
    <a href="#settings/users/a/priya">An account with no password: Priya</a>
    <a href="#account/sign-in">Account → Sign-in: links</a>
    <label>Your account <select id="mock-so-me"><option value="both" selected>A password, Authentik linked</option><option value="password">A password, nothing linked</option><option value="sso">No password (never the owner's)</option></select></label>
    <label>This browser <select id="mock-so-tailnet"><option value="on" selected>On the tailnet</option><option value="away">Not on the tailnet</option><option value="tagged">On a tagged device</option></select></label>
    <label>This browser's address <select id="mock-so-away"><option value="">The saved one</option><option value="away">Another (a LAN address)</option></select></label>
    <label>Accounts at a first sign-in <select id="mock-so-auto"><option value="off">Nobody</option><option value="anyone">Anyone Authentik signs in</option><option value="group" selected>People in a group</option></select></label>
    <label>Linking Authentik <select id="mock-so-link"><option value="ok">Links</option><option value="taken">Its account is someone else's here</option></select></label>
    <label>Confirming <select id="mock-so-confirm"><option value="password">Password only</option><option value="both">Password, or Authentik</option><option value="sso">Authentik only (no password)</option></select></label>
    <label>Authentik's answer <select id="mock-so-confirm-out"><option value="same">The same person</option><option value="other">Someone else</option><option value="down">Can't be reached</option></select></label>
    <p class="mock-note">Confirming shows when "Confirmed in the last 4 hours" (Administration) is off. The sign-in page's states are in signin.html's own panel.</p>`,
  );
  const redraw = () => route();
  group.querySelector("#mock-so-provider").onchange = (e) => {
    SO.provider = e.target.value;
    SO.tried = false;
    SO.form = null;
    SO.draft = null;
    redraw();
  };
  group.querySelector("#mock-so-env").onchange = (e) => {
    SO.env = e.target.value;
    // Nothing to fall back on, to show who can't sign in.
    linksOf("priya").ts = SO.env === "issuer" ? "" : "priya@example.com";
    redraw();
  };
  group.querySelector("#mock-so-ts").onchange = (e) => {
    SO.ts = e.target.value;
    redraw();
  };
  group.querySelector("#mock-so-me").onchange = (e) => {
    const l = linksOf("simon");
    l.password = e.target.value !== "sso";
    l.sso = e.target.value === "password" ? "" : "simon";
    l.ssoSince ||= "2026-11-02T20:10";
    redraw();
  };
  group.querySelector("#mock-so-tailnet").onchange = (e) => {
    SO.tailnet = e.target.value;
    redraw();
  };
  function syncMock() {
    group.querySelector("#mock-so-auto").value = SO.auto;
  }
  group.querySelector("#mock-so-auto").onchange = (e) => {
    SO.auto = e.target.value;
    SO.autoPick = "";
    redraw();
  };
  group.querySelector("#mock-so-away").onchange = (e) => {
    SO.away = e.target.value === "away";
    redraw();
  };
  group.querySelector("#mock-so-link").onchange = (e) => {
    SO.linkOutcome = e.target.value;
    redraw();
  };
  group.querySelector("#mock-so-confirm").onchange = (e) => {
    C.way = e.target.value;
    C.error = "";
    redraw();
  };
  group.querySelector("#mock-so-confirm-out").onchange = (e) => {
    SO.confirmOutcome = e.target.value;
  };
})();
