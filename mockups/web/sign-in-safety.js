// Signing in safely (SEC2a's design, for SEC1, SEC2b and SEC7; accounts.md#two-step-sign-in,
// #passkeys and #single-sign-on): two-step sign-in in Account → Sign-in (turning it on, moving it,
// recovery codes, turning it off), passkeys (adding, naming, removing, where they work), Require for
// everyone and password sign-in in Settings → Users → Sign-in, which name passkeys belong to,
// confirming with a passkey, and the firm offer once Bosh is on the internet (remote.md).
// Loaded after sign-on.js, before account.js, which draws Account → Sign-in with what this gives.
(() => {
  const A = window.boshAdmin,
    H = window.boshHousehold;
  const { svg, fieldError } = A,
    esc = escapeText;
  const { accounts, mainOf, accountOf } = H;
  const view = document.querySelector("main");
  A.P.passkey ||= "M7.5 8a4 4 0 1 0 0 8a4 4 0 0 0 0-8zM11.5 12H21M18 12v3.5M15 12v2.5";
  A.P.shield ||= "M12 3l7.5 3v5.5c0 4.5-3.2 8.2-7.5 9.5-4.3-1.3-7.5-5-7.5-9.5V6z";
  A.P.copy ||= "M9 9h11v11H9zM5 15H4V4h11v1";
  A.P.printer ||= "M7 9V4h10v5M7 17H4.5V9h15v8H17M7 14h10v6H7z";

  const K = {
    // The person's own authenticator app: off | on | stopped (100 wrong codes in a row).
    app: "on",
    recoveryLeft: 8,
    // Their passkeys, newest last; at most 10.
    passkeys: [
      { id: "pk1", name: "Study computer", added: "2026-10-02T09:30", last: "now" },
      { id: "pk2", name: "iPhone", added: "2026-10-04T18:40", last: "2026-11-23T21:10" },
    ],
    // Where this browser has Bosh open: "name" (the HTTPS name passkeys belong to), "other" (another
    // HTTPS name), "plain" (plain HTTP, or an IP address).
    at: "name",
    // Bosh’s address is set (Settings → Network → Address), so passkeys have a name.
    away: true,
    // …and it's reached from the internet (Funnel or a reverse proxy), so the firm offer shows.
    internet: true,
    // Password sign-in: off only while single sign-on is set up.
    passwords: true,
    // Which name passkeys belong to: Bosh’s address by default.
    pkName: "bosh.example.com",
    awayName: "bosh.example.com", // Bosh’s address's name, which the firm offer names
    pkMade: 5, // passkeys made at that name, on every account
    addOutcome: "ok", // ok | cancel | lost: what the browser does when asked to make a passkey, or no answer to saving it
    // Others' second steps, for Settings → Users: an app, and how many passkeys.
    others: { jordan: { app: "on", passkeys: 1 }, grandad: { app: "off", passkeys: 0 } },
  };
  if (sampleProfiles.joined) K.passkeys = []; // an account made a moment ago has none
  const names = () =>
    K.away
      ? [
          ["bosh.example.com", "Bosh’s address"],
          ["bosh.example.ts.net", "Its tailnet name, through Tailscale Serve"],
        ]
      : [];
  const U = () => window.boshUsers.U;
  const SO = () => window.boshSignOn;
  const me = () => H.profiles[mock.profile.id] || H.profiles.simon;
  const myAccount = () => accountOf(me().account);
  const isAdmin = () => ["owner", "admin"].includes(me().role);
  const isOwner = () => SO().isOwner();
  const ownerName = () => mainOf(accounts[0]).name;
  const required = () => !!U().twoStepAll;
  const usable = () => K.at === "name" && names().length > 0;
  const count = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
  const list = (xs) => (xs.length < 2 ? xs.join("") : `${xs.slice(0, -1).join(", ")} and ${xs.at(-1)}`);
  const who = (a) => esc(mainOf(a).name);
  const hasPassword = (a) => SO().hasPassword(a);
  // An account's second steps: its app (on, off, stopped) and its passkeys.
  // The person's passkeys that work: those made at the name passkeys belong to now.
  const working = () => K.passkeys.filter((p) => (p.at || "bosh.example.com") === K.pkName);
  const stepsOf = (a) =>
    a.id === myAccount().id
      ? { app: a.twoStep ? K.app : "off", passkeys: working().length }
      : { app: a.twoStep ? (K.others[a.id]?.app ?? "on") : "off", passkeys: K.others[a.id]?.passkeys ?? 0 };
  // Why passkeys can't be added or used in this browser, or "" where they can.
  const elsewhere = () =>
    !names().length
      ? "<strong>Passkeys need Bosh’s address.</strong> An administrator sets it up in Settings → Network → Address."
      : K.at === "plain"
        ? `<strong>${K.pkName === K.awayName ? "Passkeys need Bosh’s address." : `Passkeys work at <span class="mono">${esc(K.pkName)}</span>.`}</strong> <a class="ad-open" href="https://${esc(K.pkName)}/${esc(location.hash)}">Open this page at <span class="mono">${esc(K.pkName)}</span></a>`
        : K.at === "other"
          ? `Passkeys here belong to <span class="mono">${esc(K.pkName)}</span>. Open Bosh there to use them.`
          : "";
  const flash = (text) => window.boshAccount.flash(text);
  const rerender = (focus) => {
    route();
    if (focus) view.querySelector(focus)?.focus();
  };
  const savedMark = (id) => {
    const m = document.getElementById(id);
    if (m) m.hidden = false;
  };
  const sw = (id, label, on, hint, disabled) =>
    `<div class="switch-row"><label class="switch" for="${id}"><input type="checkbox" role="switch" id="${id}"${on ? " checked" : ""}${disabled ? " disabled" : ""} aria-describedby="${id}-hint"><span class="track" aria-hidden="true"></span><span class="switch-label">${label}</span></label><p class="hint" id="${id}-hint">${hint}</p></div>`;
  const busy = (b, text) => {
    b.setAttribute("aria-disabled", "true");
    b.innerHTML = `${svg("busy", "spin")}${text}`;
    A.say(text);
  };
  const QR = `<span class="ts-qr" role="img" aria-label="A code to scan, for the key beside it">${Array.from({ length: 81 }, (_, i) => `<i${(i * 7 + (i >> 2)) % 3 === 0 || [0, 1, 2, 9, 10, 11, 18, 19, 20, 6, 7, 8, 15, 16, 17, 24, 25, 26, 54, 55, 56, 63, 64, 65, 72, 73, 74].includes(i) ? ' class="on"' : ""}></i>`).join("")}</span>`;
  // A one-time code field (DESIGN.md#a-one-time-code-field).
  // A field that takes only the app's code is numeric and formatted as typed; one that takes a
  // recovery code too is left as typed, so a recovery code's letters and dash go in whole.
  const codeField = (id, label, hint = "", digits = false) =>
    `<div class="field"><label for="${id}">${label}</label><input id="${id}" class="sx-code${digits ? " sx-digits" : ""} mono" ${digits ? 'inputmode="numeric" maxlength="7"' : 'maxlength="9" autocapitalize="characters"'} placeholder="000 000" autocomplete="one-time-code" spellcheck="false"${hint ? ` aria-describedby="${id}-hint"` : ""}>${hint ? `<p class="hint" id="${id}-hint">${hint}</p>` : ""}</div>`;

  /* ---------- Asking it's you, before a change to sign-in ---------- */

  // The password, and the second step where two-step is on: the app's code (a recovery code works
  // too), or, with passkeys only or the app stopped, a passkey or a recovery code.
  function secondStep(prefix) {
    const a = myAccount();
    if (!a.twoStep) return "";
    const s = stepsOf(a);
    if (s.app === "on")
      return `${codeField(`${prefix}-code`, "Code from your authenticator app", "A recovery code works too.")}${usable() && s.passkeys ? `<button type="button" class="btn quiet small sx-pk-instead" data-ask-passkey>${svg("passkey")}Use a passkey instead</button>` : ""}`;
    return `${usable() && s.passkeys ? `<button type="button" class="btn secondary sx-pk-step" data-ask-passkey>${svg("passkey")}Use a passkey</button><p class="sx-or">or</p>` : ""}<div class="field"><label for="${prefix}-code">Recovery code</label><input id="${prefix}-code" class="mono" autocomplete="off" spellcheck="false" autocapitalize="characters"></div>`;
  }
  function confirmAsk(title, line, action, done, danger = false, extra = "") {
    A.openDialog(
      `<h2 id="adm-dialog-title">${title}</h2><div class="dialog-lede"><p>${line}</p></div>${extra}
      <form id="ask-form" class="dialog-form" novalidate><div class="field"><label for="ask-pw">Your password</label><input id="ask-pw" type="password" autocomplete="current-password"></div>
      ${secondStep("ask")}
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn ${danger ? "danger-fill" : "primary"}">${action}</button></div></form>`,
      false,
    );
    const D = A.dialogEl();
    D.querySelector("#ask-pw").focus();
    const finish = () => {
      A.closeDialog();
      done();
    };
    D.querySelector("[data-ask-passkey]")?.addEventListener("click", (e) => {
      if (e.currentTarget.getAttribute("aria-disabled") === "true") return;
      const pw = D.querySelector("#ask-pw");
      if (!pw.value) return fieldError(pw, "Enter your password.");
      busy(e.currentTarget, "Waiting for your passkey…");
      const form = D.querySelector("#ask-form");
      setTimeout(() => D.open && D.contains(form) && finish(), 1200);
    });
    D.querySelector("#ask-form").onsubmit = (ev) => {
      ev.preventDefault();
      const pw = D.querySelector("#ask-pw"),
        code = D.querySelector("#ask-code");
      if (!pw.value) return fieldError(pw, "Enter your password.");
      if (code && !code.value.trim())
        return fieldError(
          code,
          code.classList.contains("sx-code") ? "Type the 6 digits the app shows." : "Enter a recovery code.",
        );
      finish();
    };
  }

  /* ---------- Account → Sign-in: Two-step sign-in ---------- */

  function twoStepSection(a) {
    const s = stepsOf(a),
      on = a.twoStep;
    // The firm offer, kept on the page: an administrator without it, with Bosh on the internet.
    const offer =
      !on && isAdmin() && K.away && K.internet
        ? `<div class="notice trouble sx-offer">${svg("shield")}<p>Bosh is on the internet at <span class="mono">${esc(K.awayName)}</span>, so as an administrator, a stranger with your password could change the whole server.</p></div>`
        : "";
    if (!on)
      return `<section class="pb-section" aria-labelledby="si-2-h">
        <div class="pb-head"><h2 id="si-2-h">Two-step sign-in</h2><span class="pill">Off</span></div>
        ${offer}
        <p class="area-sub">After your password, a code from an authenticator app or one of your passkeys, so a password alone can't get in.</p>
        <button type="button" class="btn primary" data-2s-on>Turn on…</button>
        <p class="hint si-apps">Jellyfin apps can't ask for a code, so with two-step on, sign them in with Quick Connect or an app password.</p>
      </section>`;
    const stopped = s.app === "stopped";
    const low = !stopped && K.recoveryLeft <= 2;
    const appFact =
      s.app === "on"
        ? `Set up ${A.when("2026-10-02T09:20")}`
        : stopped
          ? `Stopped ${A.when("2026-11-24T06:12")}, after 100 wrong codes in a row`
          : "None";
    return `<section class="pb-section" aria-labelledby="si-2-h">
        <div class="pb-head"><h2 id="si-2-h">Two-step sign-in</h2><span class="pill ok">On</span>${required() ? '<span class="pill">Required here</span>' : ""}</div>
        ${stopped ? `<div class="notice problem">${svg("alert")}<p><strong>Someone may know your password.</strong> Codes from your app stopped working ${A.when("2026-11-24T06:12")} after 100 wrong ones in a row, which only happens after the right password. Change your password above, then set up your app again.</p></div>` : ""}
        ${low ? `<div class="notice trouble">${svg("alert")}<p>Only ${K.recoveryLeft} recovery codes left. Make new ones before they run out.</p></div>` : ""}
        <dl class="facts">
          <div><dt>Authenticator app</dt><dd>${appFact}</dd></div>
          ${s.passkeys ? `<div><dt>Passkeys</dt><dd>${s.passkeys === 1 ? "Your passkey works" : `Any of your ${s.passkeys} passkeys works`} in place of a code</dd></div>` : ""}
          <div><dt>Recovery codes</dt><dd>${K.recoveryLeft} of 10 left. Each works once, in place of a code.</dd></div>
        </dl>
        <div class="row-actions">${
          stopped
            ? '<button type="button" class="btn primary" data-2s-move>Set up your app again…</button>'
            : s.app === "on"
              ? '<button type="button" class="btn secondary" data-2s-move>Move to another app…</button>'
              : '<button type="button" class="btn secondary" data-2s-app>Add an authenticator app…</button>'
        }<button type="button" class="btn ${low ? "primary" : "secondary"}" data-2s-codes>New recovery codes…</button>${required() ? "" : '<button type="button" class="btn quiet danger" data-2s-off>Turn off…</button>'}</div>
        ${required() ? `<p class="hint">This server requires it, so it stays on.</p>` : ""}
        <p class="hint si-apps">Jellyfin apps can't ask for a code, so sign them in with <a href="#account/quick-connect">Quick Connect</a> or an <a href="#account/apps">app password</a>.</p>
      </section>`;
  }

  /* ---------- Account → Sign-in: Passkeys ---------- */

  function passkeysSection() {
    const n = K.passkeys.length,
      why = elsewhere();
    const rows = K.passkeys
      .map((p) =>
        (p.at || "bosh.example.com") !== K.pkName
          ? `<li id="pk-${p.id}">${svg("passkey")}<span class="sess-text"><strong>${esc(p.name)}</strong><small>Made at <span class="mono">${esc(p.at || "bosh.example.com")}</span>, so it no longer works</small></span><span class="sx-row-actions"><button type="button" class="btn quiet small" data-pk-remove="${p.id}" aria-label="Remove ${esc(p.name)}">Remove…</button></span></li>`
          : `<li id="pk-${p.id}">${svg("passkey")}<span class="sess-text"><strong>${esc(p.name)}</strong><small>Added ${A.when(p.added)} · ${p.last === "now" ? "used to sign in here" : p.last ? `last used ${A.when(p.last)}` : "not used yet"}</small></span><span class="sx-row-actions"><button type="button" class="btn quiet small" data-pk-rename="${p.id}" aria-label="Rename ${esc(p.name)}">Rename…</button><button type="button" class="btn quiet small" data-pk-remove="${p.id}" aria-label="Remove ${esc(p.name)}">Remove…</button></span></li>`,
      )
      .join("");
    return `<section class="pb-section" aria-labelledby="si-pk-h">
        <div class="pb-head"><h2 id="si-pk-h">Passkeys</h2></div>
        <p class="area-sub">Sign in with your fingerprint, face or screen lock, with no password or code.</p>
        ${why ? `<p class="sx-elsewhere">${svg("passkey")}<span>${why}</span></p>` : ""}
        ${n ? `<ul class="sess-list sx-pk-list">${rows}</ul>` : ""}
        ${
          why
            ? ""
            : n >= 10
              ? `<button type="button" class="btn secondary" aria-disabled="true" aria-describedby="pk-room">${svg("plus")}Add a passkey…</button><p class="hint" id="pk-room">10 is the most. Remove one to add another.</p>`
              : `<button type="button" class="btn secondary" data-pk-add aria-describedby="pk-room">${svg("plus")}Add a passkey…</button><p class="hint" id="pk-room">${n} of 10.</p>`
        }
      </section>`;
  }

  // Above the Password form, when password sign-in is off.
  function passwordNote() {
    if (K.passwords) return "";
    return `<p class="area-sub">Password sign-in is off on this server${isOwner() ? ", except yours on the home network" : ""}. ${isOwner() ? "It's" : "Yours is"} kept for when it's on again.</p>`;
  }

  /* ---------- Turning it on, moving it, recovery codes ---------- */

  // Turning on: with passkeys already, a choice of which second step; otherwise the app.
  function turnOn() {
    if (!working().length) return appDialog("on");
    A.openDialog(
      `<h2 id="adm-dialog-title">Turn on two-step sign-in</h2>
      <form id="sx-way-form" class="dialog-form" novalidate>
        <fieldset class="choice"><legend>After your password, confirm it's you with</legend>
          <label><input type="radio" name="sx-way" value="app" checked><span>An authenticator app<small>A six-digit code that changes every 30 seconds.</small></span></label>
          <label><input type="radio" name="sx-way" value="passkeys"${usable() ? "" : " disabled"}><span>Your passkeys<small>${
            usable()
              ? `${working()
                  .map((p) => esc(p.name))
                  .join(" or ")}, here or on any device that has one.`
              : elsewhere()
          }</small></span></label>
        </fieldset>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Continue</button></div></form>`,
      false,
    );
    const D = A.dialogEl();
    D.querySelector("[name=sx-way]:checked").focus();
    D.querySelector("#sx-way-form").onsubmit = (ev) => {
      ev.preventDefault();
      if (D.querySelector("[name=sx-way]:checked").value === "app") return appDialog("on");
      A.closeDialog();
      confirmAsk("Use your passkeys?", "Next, use one of them, to check it works.", "Continue", () => {
        A.openDialog(
          `<h2 id="adm-dialog-title">Use your passkey</h2><div class="dialog-lede" id="pk-wait"><p>${svg("busy", "spin")} Waiting for your passkey…</p></div>
          <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button></div>`,
          false,
        );
        A.say("Waiting for your passkey…");
        setTimeout(() => {
          const D2 = A.dialogEl();
          if (!D2.open || !D2.querySelector("#pk-wait")) return;
          myAccount().twoStep = true;
          K.app = "off";
          recoveryCodes(true);
        }, 1400);
      });
    };
  }
  // The app: "on" (turning two-step on, with the password), "move" (to another app, once the
  // password and current second step are given), "add" (an app beside passkeys).
  function appDialog(how) {
    const steps = how === "on";
    A.openDialog(
      `<h2 id="adm-dialog-title">${how === "move" ? (K.app === "stopped" ? "Set up your app again" : "Move to another app") : how === "add" ? "Add an authenticator app" : "Turn on two-step sign-in"}</h2>
      ${steps ? '<ol class="steps-line" aria-label="Steps"><li aria-current="step">Your app</li><li>Recovery codes</li></ol>' : ""}
      <div class="dialog-lede"><p>In your authenticator app, add an account by scanning this, or typing the key.</p></div>
      <form id="ts-form" class="dialog-form" novalidate>
        <div class="ts-pair">${QR}
          <div class="field"><label for="ts-key">Key</label><div class="copy-row"><input id="ts-key" class="mono" readonly value="JBSW Y3DP EHPK 3PXP"><button type="button" class="btn secondary" data-copy-key>${svg("copy")}Copy</button></div><p class="hint copy-said" id="ts-key-said" role="status"></p><a class="sx-open-app" href="otpauth://totp/Bosh:simon?secret=JBSWY3DPEHPK3PXP&amp;issuer=Bosh">Open in your authenticator app</a></div></div>
        ${steps ? '<div class="field"><label for="ts-pw">Your password</label><input id="ts-pw" type="password" autocomplete="current-password"></div>' : ""}
        ${codeField("ts-code", "The code your app shows", how === "move" ? "Your old app's codes stop working once this one's checked." : "", true)}
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Check the code</button></div></form>`,
      false,
    );
    const D = A.dialogEl();
    (D.querySelector("#ts-pw") || D.querySelector("#ts-code")).focus();
    D.querySelector("[data-copy-key]").onclick = () => {
      navigator.clipboard?.writeText(D.querySelector("#ts-key").value.replace(/\s/g, "")).catch(() => {});
      D.querySelector("#ts-key-said").textContent = "Copied.";
    };
    D.querySelector("#ts-form").onsubmit = (ev) => {
      ev.preventDefault();
      const pw = D.querySelector("#ts-pw"),
        c = D.querySelector("#ts-code");
      if (pw && !pw.value) return fieldError(pw, "Enter your password.");
      if (!/^\d{6}$/.test(c.value.replace(/[\s-]/g, ""))) return fieldError(c, "Type the 6 digits your app shows now.");
      myAccount().twoStep = true;
      K.app = "on";
      if (how === "on") return recoveryCodes(true);
      A.closeDialog();
      flash(
        how === "add"
          ? "Your authenticator app is set up. Its codes and your passkeys both work."
          : "Moved. Only the new app's codes work now.",
      );
      rerender("h1");
    };
  }
  function recoveryCodes(fresh) {
    const codes = [
      "4F7K-Q2MX",
      "T9WD-H3NB",
      "C8ZR-P6LY",
      "V2JS-K7EA",
      "M5UT-X9QF",
      "B3GN-W8RD",
      "Y6PL-J4CH",
      "E2KV-N7TS",
      "R9FA-Z5MB",
      "H4XQ-D8WU",
    ];
    const show = () => {
      A.openDialog(
        `<h2 id="adm-dialog-title">${fresh ? "Two-step sign-in is on" : "New recovery codes"}</h2>
      ${fresh && K.app === "on" ? '<ol class="steps-line" aria-label="Steps"><li>Your app</li><li aria-current="step">Recovery codes</li></ol>' : ""}
      <div class="dialog-lede"><p>Each signs you in once in place of your second step, and they're shown only now.${fresh ? "" : " Your old codes have stopped working."}</p></div>
      <ol class="rc-list" id="rc-list">${codes.map((c) => `<li class="mono">${c}</li>`).join("")}</ol>
      <p class="copy-said" id="rc-said" role="status"></p>
      <div class="dialog-foot"><button type="button" class="btn secondary" data-rc-copy>${svg("copy")}Copy</button><button type="button" class="btn secondary sx-print" data-rc-print>${svg("printer")}Print</button><button type="button" class="btn primary" data-close>I've kept them</button></div>`,
        false,
      );
      const D = A.dialogEl();
      D.querySelector("[data-rc-copy]").focus();
      D.onclick = (e) => {
        if (e.target.closest("[data-rc-copy]")) {
          navigator.clipboard?.writeText(codes.join("\n")).catch(() => {});
          D.querySelector("#rc-said").textContent = "Copied the 10 codes.";
        }
        // Printing shows only the codes (sign-in-safety.css); a TV has no Print.
        if (e.target.closest("[data-rc-print]")) {
          document.body.classList.add("printing-codes");
          addEventListener("afterprint", () => document.body.classList.remove("printing-codes"), { once: true });
          window.print();
        }
      };
      setTimeout(() =>
        D.addEventListener(
          "close",
          () => {
            K.recoveryLeft = 10;
            if (fresh) flash("Two-step sign-in is on.");
            if (location.hash.startsWith("#account/sign-in")) rerender("h1");
          },
          { once: true },
        ),
      );
    };
    if (fresh) show();
    else
      confirmAsk(
        "Make new recovery codes?",
        "Your 10 new codes replace the old ones, which stop working.",
        "Make new codes",
        show,
      );
  }

  /* ---------- Passkeys: adding, renaming, removing ---------- */

  // The name a new passkey starts with: this browser and system, as Sessions name them.
  const guessName = () => "Chrome on a Mac";
  // None was made, or the server doesn't have the one made: what to do, and Try again.
  function noPasskey(title, line) {
    A.redrawDialog(`<h2 id="adm-dialog-title">${title}</h2><div class="dialog-lede"><p>${line}</p></div>
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Close</button><button type="button" class="btn primary" data-pk-again>Try again</button></div>`);
    const again = A.dialogEl().querySelector("[data-pk-again]");
    again.focus();
    again.onclick = () => {
      A.closeDialog();
      K.addOutcome = "ok";
      addPasskey();
    };
  }
  function addPasskey() {
    SO().confirmAccount(myAccount(), "Add a passkey?", "Next, your browser asks to make one.", "Continue", () => {
      A.openDialog(
        `<h2 id="adm-dialog-title">Add a passkey</h2><div class="dialog-lede" id="pk-wait"><p>${svg("busy", "spin")} Waiting for your browser…</p></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button></div>`,
        false,
      );
      A.say("Waiting for your browser…");
      setTimeout(() => {
        const D = A.dialogEl();
        if (!D.open || !D.querySelector("#pk-wait")) return;
        if (K.addOutcome === "cancel")
          return noPasskey("No passkey was made", "The browser's window was closed, or timed out.");
        nameDialog(null);
      }, 1400);
    });
  }
  // Naming a new passkey, or renaming one: a dialog that waits for its Save.
  function nameDialog(p) {
    const html = `<h2 id="adm-dialog-title">${p ? `Rename ${esc(p.name)}` : "Name your passkey"}</h2>
      <form id="pk-form" class="dialog-form" novalidate><div class="field"><label for="pk-name">Name</label><input id="pk-name" value="${esc(p ? p.name : guessName())}" maxlength="50" autocomplete="off" aria-describedby="pk-name-hint"><p class="hint" id="pk-name-hint">So you can tell it apart: the device, or where it's kept.</p></div>
      <div class="dialog-foot end">${p ? '<button type="button" class="btn quiet" data-close>Cancel</button>' : ""}<button class="btn primary">Save</button></div></form>`;
    if (p) A.openDialog(html, false);
    else A.redrawDialog(html);
    const D = A.dialogEl();
    // A new one's named already, and there's nothing to go back to.
    if (p) A.editing();
    const input = D.querySelector("#pk-name");
    input.focus();
    input.select();
    D.querySelector("#pk-form").onsubmit = (ev) => {
      ev.preventDefault();
      const v = input.value.trim();
      if (!v) return fieldError(input, "Give it a name.");
      // No answer: it may have been added all the same. Saved again, Bosh can't take that one any more.
      if (!p && K.addOutcome === "lost") {
        if (D.querySelector("#pk-lost"))
          return noPasskey(
            "Your passkey wasn't added",
            "Your browser made one, but Bosh doesn't have it, so it won't sign you in. Remove it from the device, in its saved passwords, then try again.",
          );
        D.querySelector("#pk-form .dialog-foot").insertAdjacentHTML(
          "beforebegin",
          `<div id="pk-lost" role="alert"><div class="notice problem">${svg("alert")}<p>Can't reach the server. Check that it's running, then try again.</p></div><p class="hint">Your browser made the passkey, but Bosh may not have it, so it may not sign you in. Try again.</p></div>`,
        );
        return;
      }
      if (p) p.name = v;
      else K.passkeys.push({ id: `pk${Date.now()}`, name: v, added: "2026-11-24T20:05", last: "", at: K.pkName });
      A.closeDialog();
      flash(
        p
          ? `Renamed to ${esc(v)}.`
          : `Added ${esc(v)}. ${myAccount().twoStep ? "It signs you in, and works in place of a code." : "It signs you in with no password."}`,
      );
      rerender("h1");
    };
  }
  function removePasskey(p) {
    const a = myAccount(),
      s = stepsOf(a);
    // The last passkey of an account whose only second step is passkeys.
    const last = a.twoStep && s.app !== "on" && s.passkeys === 1 && working().includes(p);
    if (last)
      return A.openDialog(
        `<h2 id="adm-dialog-title">${esc(p.name)} is your only second step</h2><div class="dialog-lede"><p>${required() ? "This server requires one, so add an authenticator app or another passkey before removing it." : "Add an authenticator app or another passkey before removing it, or turn two-step sign-in off."}</p></div>
        <div class="dialog-foot end"><button type="button" class="btn primary" data-close>OK</button></div>`,
        false,
      );
    A.askFirst({
      title: `Remove ${esc(p.name)}?`,
      body: "<p>It won't sign you in any more. Remove it from the device too, in its saved passwords.</p>",
      confirm: "Remove",
      onConfirm: () => {
        K.passkeys = K.passkeys.filter((x) => x !== p);
        flash(`Removed ${esc(p.name)}.`);
        rerender("h1");
      },
    });
  }

  /* ---------- Settings → Users → Sign-in ---------- */

  // Accounts that sign in with a password, and those of them without a second step.
  const withPassword = () => accounts.filter((a) => !a.disabled && hasPassword(a));
  const hasSecond = (a) => a.twoStep || stepsOf(a).passkeys > 0;
  const withoutTwoStep = () => withPassword().filter((a) => !hasSecond(a));
  // Accounts that only a password signs in: no provider link, passkey or Tailscale link (the owner
  // keeps a password at home, so isn't counted).
  const passwordOnly = () =>
    withPassword().filter((a) => {
      const l = SO().linksOf(a.id);
      return mainOf(a).role !== "owner" && !l.sso && !stepsOf(a).passkeys && !(SO().SO.ts === "on" && l.ts);
    });
  function settingsSections() {
    const iUse = hasSecond(myAccount()),
      req = required();
    const missing = withoutTwoStep(),
      all = withPassword();
    const owner = isOwner();
    const pkNames = names();
    return `<section class="pb-section" aria-labelledby="sx-2-h">
        <div class="pb-head"><h2 id="sx-2-h">Two-step sign-in</h2>${req ? '<span class="pill ok">Required</span>' : ""}<span class="saved-note" id="saved-sx-2" hidden>${svg("check")}Saved</span></div>
        <dl class="facts"><div><dt>With a second step</dt><dd>${all.length - missing.length} of the ${count(all.length, "account")} with a password${missing.length ? `<a class="sx-dd-link" href="#settings/users" data-sx-filter>See who doesn't</a>` : ""}</dd></div></dl>
        ${sw("sx-require", "Require it of everyone", req, iUse ? "Accounts without a second step are signed out everywhere, and set one up at their next sign-in. Their Jellyfin apps then sign in with Quick Connect or an app password." : 'Turn it on for your own account first, in <a href="#account/sign-in">Account → Sign-in</a>.', !iUse && !req)}
      </section>
      <section class="pb-section" aria-labelledby="sx-pk-h">
        <div class="pb-head"><h2 id="sx-pk-h">Passkeys</h2><span class="saved-note" id="saved-sx-pk" hidden>${svg("check")}Saved</span></div>
        ${
          pkNames.length
            ? `<fieldset class="choice sx-names"><legend>Passkeys belong to</legend>${pkNames
                .map(
                  ([n, what]) =>
                    `<label><input type="radio" name="sx-pk-name" value="${n}"${K.pkName === n ? " checked" : ""}${owner ? "" : " disabled"}><span><span class="mono">${n}</span><small>${what}</small></span></label>`,
                )
                .join("")}</fieldset>
        <p class="hint">A passkey works only at the name it was made at, so people open Bosh there to use theirs. ${count(K.pkMade, "passkey")} ${K.pkMade === 1 ? "was" : "were"} made at <span class="mono">${esc(K.pkName)}</span>.${owner ? "" : ` Only ${esc(ownerName())}, the owner, changes it.`}</p>`
            : `<p class="area-sub">Passkeys need Bosh’s address, set up in <a href="#settings/network/address">Network → Address</a>.</p>`
        }
      </section>`;
  }

  // After single sign-on's sections, which it depends on: password sign-in, while a provider is set up.
  function passwordSection() {
    const provider = SO().SO;
    const live = provider.provider !== "none";
    const owner = isOwner();
    const blocked = passwordOnly();
    const pwHint = (() => {
      if (live && provider.provider === "off") return `Turn on Sign in with ${esc(provider.name)} first.`;
      if (K.passwords && blocked.length)
        return `${list(blocked.map((a) => `<a href="#settings/users/a/${a.id}">${who(a)}</a>`))} ${blocked.length === 1 ? "signs" : "sign"} in only with a password, so it stays on until ${blocked.length === 1 ? "they link" : "each links"} ${esc(provider.name)} or ${blocked.length === 1 ? "add" : "adds"} a passkey.`;
      return `When it's off, people sign in with ${esc(provider.name)}, a passkey or Tailscale, and Jellyfin apps with Quick Connect or an app password. ${owner ? "Your" : esc(possessive(ownerName()))} password, the owner's, still works on the home network.`;
    })();
    return `${
      live
        ? `<section class="pb-section" aria-labelledby="sx-pw-h">
        <div class="pb-head"><h2 id="sx-pw-h">Password sign-in</h2>${K.passwords ? "" : '<span class="pill">Off</span>'}<span class="saved-note" id="saved-sx-pw" hidden>${svg("check")}Saved</span></div>
        ${sw("sx-passwords", "Sign in with a password", K.passwords, `${pwHint}${owner ? "" : ` Only ${esc(ownerName())}, the owner, changes it.`}`, !owner || (K.passwords && (blocked.length || provider.provider === "off")))}
      </section>`
        : ""
    }`;
  }

  /* ---------- Settings → Users → an account ---------- */

  // The Two-step fact on an account's page, with turning it off for someone who's lost their phone.
  function accountFact(a) {
    if (SO().through(a)) return `Through ${esc(SO().SO.name)}, which has its own`;
    const s = stepsOf(a);
    if (!a.twoStep && !s.passkeys) return `Off${required() ? ": sets it up at the next sign-in" : ""}`;
    const how =
      s.app === "stopped"
        ? "Its app stopped after 100 wrong codes in a row"
        : !a.twoStep
          ? `Off, with ${count(s.passkeys, "passkey")}`
          : s.app === "on"
            ? `On, with an authenticator app${s.passkeys ? ` and ${count(s.passkeys, "passkey")}` : ""}`
            : `On, with ${count(s.passkeys, "passkey")}`;
    const mine = a.id === myAccount().id;
    const canReset = a.twoStep && !mine && !a.disabled && (isOwner() || mainOf(a).role !== "owner");
    return `${a.twoStep ? svg("check") : ""}${how}${canReset ? `<button type="button" class="btn quiet danger small" data-sx-reset="${a.id}" aria-label="Turn off ${possessive(who(a))} two-step sign-in">Turn off…</button>` : ""}`;
  }

  /* ---------- The firm offer, once Bosh’s address is saved ---------- */

  function offer() {
    const others = accounts.filter(
      (a) => !a.disabled && a.id !== myAccount().id && ["owner", "admin"].includes(mainOf(a).role) && !a.twoStep,
    );
    const rest = others.length
      ? `<p>${list(others.map(who))}, also ${others.length === 1 ? "an administrator, is" : "administrators, are"} asked at their next sign-in.</p>`
      : "";
    if (myAccount().twoStep)
      return A.say(
        `Saved. Bosh is on the internet at ${K.awayName}.${others.length ? " Other administrators are asked to turn on two-step sign-in." : ""}`,
      );
    A.openDialog(
      `<span class="confirm-chip sx-chip">${svg("shield")}</span><h2 id="adm-dialog-title">Turn on two-step sign-in?</h2>
      <div class="dialog-lede"><p>Bosh is on the internet at <span class="mono">${esc(K.awayName)}</span> now, so as an administrator, a stranger with your password could change the whole server.</p>${rest}</div>
      <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Not now</button><button type="button" class="btn primary" data-sx-offer-go>Turn it on…</button></div>`,
      false,
    );
    const D = A.dialogEl();
    D.querySelector("[data-sx-offer-go]").focus();
    D.querySelector("[data-sx-offer-go]").onclick = () => {
      A.closeDialog();
      location.hash = "#account/sign-in";
      setTimeout(turnOn, 50);
    };
  }

  /* ---------- Confirming for administration ---------- */

  // The code field where the account's app is on; a recovery code where it has passkeys only.
  function confirmCode(err) {
    const a = myAccount();
    if (!a.twoStep) return "";
    const app = stepsOf(a).app === "on";
    return `<div class="field"><label for="confirm-code">${app ? "Code from your authenticator app" : "Recovery code"}</label>
        <input id="confirm-code" class="${app ? "sx-code " : ""}mono"${app ? ' maxlength="9" placeholder="000 000" autocomplete="one-time-code" spellcheck="false" autocapitalize="characters"' : ' autocomplete="off"'} ${app ? ' aria-describedby="confirm-code-hint"' : ""}${err === "code" ? ' aria-invalid="true"' : ""}>
        ${err === "code" ? `<p class="field-error" role="alert">${svg("alert")}${app ? "Type the 6 digits the app shows, or a recovery code." : "Enter a recovery code."}</p>` : ""}${app ? '<p class="hint" id="confirm-code-hint">A recovery code works too.</p>' : ""}</div>`;
  }
  // A passkey confirms by itself; elsewhere, why it can't.
  function confirmPasskey() {
    if (!working().length) return "";
    const why = elsewhere();
    return why
      ? `<p class="hint sx-confirm-why">${why}</p>`
      : `<button type="button" class="btn secondary" id="confirm-passkey">${svg("passkey")}Use a passkey</button>`;
  }
  // With password sign-in off, confirming is through the provider or a passkey (the owner at home
  // still has the password).
  const passwordConfirms = () => K.passwords || isOwner();

  window.boshSafety = {
    K,
    secondStep,
    twoStepSection,
    passkeysSection,
    passwordNote,
    confirmAsk,
    settingsSections,
    passwordSection,
    hasPasskey: (a) => stepsOf(a).passkeys > 0,
    lacksSecond: (a) => !a.disabled && hasPassword(a) && !hasSecond(a),
    accountFact,
    confirmCode,
    confirmPasskey,
    passwordConfirms,
    offer,
  };

  /* ---------- Events ---------- */

  document.addEventListener("change", (e) => {
    const t = e.target;
    if (t.id === "sx-require") {
      if (!t.checked) {
        U().twoStepAll = false;
        rerender("#sx-require");
        savedMark("saved-sx-2");
        return A.say("Two-step sign-in isn't required now. Saved.");
      }
      t.checked = false;
      const out = withoutTwoStep();
      // Accounts with passkeys but two-step off: their passkeys become their second step.
      const turned = withPassword().filter((a) => !a.twoStep && stepsOf(a).passkeys);
      return A.askFirst({
        title: "Require two-step sign-in?",
        body: `${
          out.length
            ? `<p>${list(out.map(who))} ${out.length === 1 ? "has" : "have"} no second step, so ${out.length === 1 ? "is" : "are"} signed out everywhere now, Jellyfin apps too, and ${out.length === 1 ? "sets one" : "each set one"} up at the next sign-in.</p>`
            : "<p>Everyone with a password has a second step, so nobody is signed out.</p>"
        }${
          turned.length
            ? `<p>${turned.length === 1 ? "1 account will use its passkeys" : `${turned.length} accounts will use their passkeys`} as the second step.</p>`
            : ""
        }`,
        confirm: "Require it",
        danger: false,
        onConfirm: () => {
          U().twoStepAll = true;
          let mine = false;
          turned.forEach((a) => {
            a.twoStep = true;
            if (a.id === myAccount().id) ((K.app = "off"), (mine = true));
            else K.others[a.id] = { ...K.others[a.id], app: "off" };
          });
          U().flash = out.length
            ? `Required. ${list(out.map(who))} ${out.length === 1 ? "sets it up" : "set it up"} at the next sign-in.`
            : "Required.";
          rerender("h1");
          // Yours turned on with your passkeys: your recovery codes come now.
          if (mine) setTimeout(() => recoveryCodes(true));
        },
      });
    }
    if (t.id === "sx-passwords") {
      const name = esc(SO().SO.name);
      if (t.checked) {
        K.passwords = true;
        rerender("#sx-passwords");
        savedMark("saved-sx-pw");
        return A.say("Password sign-in is on. Saved.");
      }
      t.checked = true;
      return A.askFirst({
        title: "Turn off password sign-in?",
        body: `<p>The sign-in page offers only ${name}, passkeys and Tailscale, and Jellyfin apps sign in with Quick Connect or an app password. Browsers and apps signed in now stay signed in.</p><p>If ${name} is down, your password still signs you in on the home network.</p>`,
        confirm: "Turn it off",
        danger: false,
        onConfirm: () => {
          K.passwords = false;
          U().flash = `Password sign-in is off. People sign in with ${name}, a passkey or Tailscale.`;
          rerender("h1");
        },
      });
    }
    if (t.name === "sx-pk-name") {
      const was = K.pkName,
        to = t.value;
      document.querySelector(`[name=sx-pk-name][value="${was}"]`).checked = true;
      const save = () => {
        K.pkName = to;
        K.pkMade = 0;
        // Everyone's passkeys made at the old name stop working; each adds theirs again.
        Object.values(K.others).forEach((o) => (o.passkeys = 0));
        rerender(`[name=sx-pk-name][value="${to}"]`);
        savedMark("saved-sx-pk");
        A.say("Saved.");
      };
      if (!K.pkMade) return save();
      return A.askFirst({
        title: `Move passkeys to ${esc(to)}?`,
        body: `<p>The ${count(K.pkMade, "passkey")} made at <span class="mono">${esc(was)}</span> stop working, and each person adds theirs again at <span class="mono">${esc(to)}</span>. Accounts whose only second step is a passkey use a recovery code until then.</p>`,
        confirm: "Move them",
        onConfirm: save,
      });
    }
  });
  document.addEventListener("input", (e) => {
    // An app-only code is formatted as it's typed (a space after the third digit; a pasted dash goes).
    if (!e.target.classList?.contains("sx-digits")) return;
    const d = e.target.value.replace(/\D/g, "").slice(0, 6);
    e.target.value = d.length > 3 ? `${d.slice(0, 3)} ${d.slice(3)}` : d;
  });
  document.addEventListener("click", (e) => {
    const t = e.target;
    if (t.closest("[aria-disabled=true]")) return;
    // Changing the password: a passkey in place of the code, after the current password.
    const pk = t.closest("#pw-form [data-ask-passkey]");
    if (pk) {
      const f = pk.closest("form"),
        now = f.querySelector("#pw-now");
      if (!now.value) return fieldError(now, "Enter your current password.");
      busy(pk, "Waiting for your passkey…");
      return setTimeout(() => {
        if (!f.isConnected) return;
        f.dataset.passkey = "1";
        pk.outerHTML = `<p class="sx-pk-done">${svg("check")}Passkey checked.</p>`;
        A.say("Passkey checked.");
        f.querySelector("#pw-code")?.closest(".field")?.remove();
        f.querySelector(".sx-or")?.remove();
      }, 1200);
    }
    if (t.closest("[data-2s-on]")) return turnOn();
    if (t.closest("[data-2s-codes]")) return recoveryCodes(false);
    if (t.closest("[data-2s-move]"))
      return confirmAsk(
        K.app === "stopped" ? "Set up your app again?" : "Move to another app?",
        K.app === "stopped"
          ? "Your app's codes have stopped, so confirm with a recovery code."
          : "Confirm with your current app first.",
        "Continue",
        () => appDialog("move"),
      );
    if (t.closest("[data-2s-app]"))
      return confirmAsk("Add an authenticator app?", "Its codes work as well as your passkeys.", "Continue", () =>
        appDialog("add"),
      );
    if (t.closest("[data-2s-off]"))
      return confirmAsk(
        "Turn off two-step sign-in?",
        "Afterward, your password alone signs you in. Your recovery codes stop working; your passkeys still sign you in.",
        "Turn it off",
        () => {
          myAccount().twoStep = false;
          K.app = "off";
          flash("Two-step sign-in is off.");
          rerender("h1");
        },
        true,
      );
    if (t.closest("[data-pk-add]")) return addPasskey();
    const rn = t.closest("[data-pk-rename]");
    if (rn) return nameDialog(K.passkeys.find((p) => p.id === rn.dataset.pkRename));
    const rm = t.closest("[data-pk-remove]");
    if (rm) return removePasskey(K.passkeys.find((p) => p.id === rm.dataset.pkRemove));
    if (t.closest("[data-sx-filter]")) U().filter = "no-two-step";
    const reset = t.closest("[data-sx-reset]");
    if (reset) {
      const a = accountOf(reset.dataset.sxReset),
        n = stepsOf(a).passkeys;
      return A.askFirst({
        title: `Turn off ${possessive(who(a))} two-step sign-in?`,
        body: `<p>For when ${who(a)} has lost their ${stepsOf(a).app !== "off" ? "phone" : "devices"} and recovery codes. ${who(a)} is signed out everywhere, ${required() ? (n ? "their passkeys are removed, and they set it up again at the next sign-in" : "and sets it up again at the next sign-in") : "and their password alone signs them in until they set it up again"}.</p>${n && !required() ? `<label class="check-row"><input type="checkbox" id="sx-reset-pk"><span><strong>Also remove ${n === 1 ? "their passkey" : `their ${n} passkeys`}</strong><small>If a device that has one is lost too.</small></span></label>` : ""}`,
        confirm: "Turn it off",
        onConfirm: () => {
          const pk = required() || A.dialogEl().querySelector("#sx-reset-pk")?.checked;
          a.twoStep = false;
          K.others[a.id] = { app: "off", passkeys: pk ? 0 : n };
          A.say(`${possessive(mainOf(a).name)} two-step sign-in is off, and they're signed out everywhere.`);
          rerender("h1");
        },
      });
    }
    const cp = t.closest("#confirm-passkey");
    if (cp) {
      busy(cp, "Waiting for your passkey…");
      setTimeout(() => {
        mock.confirmed = true;
        A.say("Confirmed. Bosh won’t ask again for 4 hours.");
        route();
        view.querySelector("h1")?.focus();
      }, 1200);
    }
  });

  /* ---------- The mockup's controls ---------- */

  const group = addMock(
    "Signing in safely (SEC2a)",
    `
    <a href="#account/sign-in">Account → Sign-in: two-step and passkeys</a>
    <a href="#settings/users/sign-in">Settings → Users → Sign-in: required, passwords, passkeys' name</a>
    <a href="#settings/users/a/jordan">An account's two-step: Jordan</a>
    <a href="#settings/network/address" data-sx-mock-offer>Saving Bosh’s address: the firm offer</a>
    <label>Your two-step <select id="mock-sx-two">
      <option value="off">Off</option>
      <option value="on" selected>On, with an app</option>
      <option value="passkeys">On, with passkeys only</option>
      <option value="stopped">On, the app stopped (100 wrong codes)</option></select></label>
    <label>Your passkeys <select id="mock-sx-pk"><option value="0">None</option><option value="2" selected>Two</option><option value="10">Ten, the most</option></select></label>
    <label>Recovery codes left <select id="mock-sx-rc"><option value="8" selected>8</option><option value="2">2</option></select></label>
    <label>This browser's address <select id="mock-sx-at"><option value="name" selected>Passkeys' name (HTTPS)</option><option value="other">Another HTTPS name</option><option value="plain">Plain HTTP or an IP address</option></select></label>
    <label>Making a passkey <select id="mock-sx-add"><option value="ok">The browser makes one</option><option value="cancel">Canceled, or timed out</option><option value="lost">Made, but no answer to saving it</option></select></label>
    <label><input type="checkbox" id="mock-sx-away" checked> Bosh’s address is set</label>
    <label><input type="checkbox" id="mock-sx-req"> Two-step required of everyone</label>
    <label><input type="checkbox" id="mock-sx-pw" checked> Password sign-in on</label>
    <label><input type="checkbox" id="mock-sx-grandad"> Grandad has another way in (Authentik)</label>
    <p class="mock-note">The sign-in page's states are in signin.html's own panel. Confirming shows when "Confirmed in the last 4 hours" (Administration) is off; Single sign-on's "Signed in as an administrator, not the owner" (Users) shows the read-only settings.</p>`,
  );
  const redraw = () => route();
  group.querySelector("#mock-sx-two").onchange = (e) => {
    const v = e.target.value,
      a = accountOf("simon");
    a.twoStep = v !== "off";
    K.app = v === "on" ? "on" : v === "stopped" ? "stopped" : "off";
    if (v === "passkeys" && !K.passkeys.length) {
      group.querySelector("#mock-sx-pk").value = "2";
      group.querySelector("#mock-sx-pk").dispatchEvent(new Event("change"));
    }
    redraw();
  };
  const morePasskeys = [
    "Work laptop",
    "iPad",
    "YubiKey",
    "Pixel",
    "Living room PC",
    "Spare YubiKey",
    "Old iPhone",
    "Firefox on Linux",
  ];
  group.querySelector("#mock-sx-pk").onchange = (e) => {
    const n = Number(e.target.value);
    const base = [
      { id: "pk1", name: "Study computer", added: "2026-10-02T09:30", last: "now" },
      { id: "pk2", name: "iPhone", added: "2026-10-04T18:40", last: "2026-11-23T21:10" },
    ];
    K.passkeys = n
      ? [
          ...base,
          ...morePasskeys
            .slice(0, n - 2)
            .map((name, i) => ({ id: `pkx${i}`, name, added: "2026-11-0" + (i + 1) + "T12:00", last: "" })),
        ]
      : [];
    redraw();
  };
  group.querySelector("#mock-sx-rc").onchange = (e) => {
    K.recoveryLeft = Number(e.target.value);
    redraw();
  };
  group.querySelector("#mock-sx-at").onchange = (e) => {
    K.at = e.target.value;
    redraw();
  };
  group.querySelector("#mock-sx-add").onchange = (e) => {
    K.addOutcome = e.target.value;
  };
  group.querySelector("#mock-sx-away").onchange = (e) => {
    K.away = e.target.checked;
    redraw();
  };
  group.querySelector("#mock-sx-req").onchange = (e) => {
    U().twoStepAll = e.target.checked;
    redraw();
  };
  group.querySelector("#mock-sx-pw").onchange = (e) => {
    K.passwords = e.target.checked;
    redraw();
  };
  group.querySelector("#mock-sx-grandad").onchange = (e) => {
    SO().linksOf("grandad").sso = e.target.checked ? "grandad" : "";
    redraw();
  };
  group.querySelector("[data-sx-mock-offer]").addEventListener("click", () => {
    K.away = true;
    group.querySelector("#mock-sx-away").checked = true;
    setTimeout(offer, 300);
  });
  // Settings → Users' "No second step" filter, reached from "See who doesn't".
  renderHooks.push(() => {
    group.querySelector("#mock-sx-req").checked = required();
    group.querySelector("#mock-sx-pw").checked = K.passwords;
  });
})();
