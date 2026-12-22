// A simulated connection. Only display settings survive a save.
// ?mail=on, test (setup fails once), down or refused (connected, but every
// test fails), environment (set there, so read-only). failed, limited and unknown are an invitation's (users.js).
(() => {
  const A = window.boshAdmin,
    esc = escapeText;
  const sample = new URLSearchParams(location.search).get("mail");
  const hub = "#settings/connections",
    smtp = hub + "/smtp";
  const standardPorts = { STARTTLS: "587", TLS: "465" };
  const defaults = { host: "", port: standardPorts.STARTTLS, encryption: "STARTTLS", from: "" };
  let saved = null;
  const failures = {
    test: "Couldn’t connect. Check the server address and port, then try again.",
    refused: "The mail server refused the sign-in. Check the username and password.",
  };
  failures.down = failures.test;
  let failure = failures[sample] || "";
  const links = [];
  function example() {
    saved = { ...defaults, host: "smtp.example.com", from: "library@example.com" };
  }
  const outside = sample === "environment";
  if (["on", "environment", "down", "refused", "failed", "limited", "unknown"].includes(sample)) example();
  // What the last test found: filled in by test(), which also announces it.
  const status = '<div id="mail-status"></div>';
  function section() {
    const offline = saved && failure && sample !== "test";
    return `<section class="pb-section" aria-labelledby="mail-h"><div class="pb-head"><h2 id="mail-h">Mail server</h2>${offline ? '<span class="pill bad">Not working</span>' : ""}</div>
      ${offline ? `<p class="field-error">${A.svg("alert")}${failure}</p>` : ""}
      <p class="area-sub mail-from">${saved ? esc(saved.from) : "Connect an SMTP server for outgoing email."}</p>
      <div class="row-actions"><a class="btn secondary" href="${smtp}">${saved ? "Manage mail server" : "Set up email"}</a></div></section>`;
  }
  function page(origin = [hub, "Connections"]) {
    const replacing = saved && !outside && location.hash === smtp + "/edit";
    const back = replacing ? [smtp, "Mail server"] : origin;
    const head = A.areaHead("connections", {
      title: replacing ? "Replace mail server" : "Mail server",
      guide: "smtp",
      back,
    });
    if (saved && !replacing)
      return (
        head +
        `<div class="inv-made">
      <dl class="facts"><div><dt>SMTP server</dt><dd>${esc(saved.host)}</dd></div>
      <div><dt>Port</dt><dd>${saved.port} · ${saved.encryption}</dd></div>
      <div><dt>From</dt><dd>${esc(saved.from)}</dd></div></dl>
      ${outside ? `<p class="rp-locked">${A.svg("lock")}<span>Set by the <span class="mono">BOSH_SMTP_…</span> variables in the server’s environment.</span></p>` : ""}
      <div class="row-actions"><button class="btn secondary" id="mail-test">Test connection</button>${outside ? "" : `<a class="btn quiet" href="${smtp}/edit">Replace…</a><button class="btn quiet danger" id="mail-remove">Disconnect…</button>`}</div>${status}
      ${links.length ? `<div class="row-actions">${links.join("")}</div>` : ""}</div>`
      );
    const m = saved || defaults;
    return (
      head +
      `<form id="mail-form" class="inv-form" autocomplete="off">
      <p class="area-sub">${saved ? "The current server stays connected until the new one passes the test." : "Use the outgoing mail settings from your email provider."}</p>
      <div class="field"><label for="mail-host">SMTP server</label><input required id="mail-host" pattern="[a-zA-Z0-9.\\-]+" title="Enter a host name without a protocol or port." spellcheck="false" autocapitalize="none" placeholder="smtp.example.com" value="${esc(m.host)}"></div>
      <div class="lim-row"><div class="field grow"><label for="mail-security">Encryption</label><div class="control"><select id="mail-security"><option>STARTTLS</option><option${m.encryption === "TLS" ? " selected" : ""}>TLS</option></select>${A.svg("down", "chev")}</div></div>
      <div class="field num"><label for="mail-port">Port</label><input required id="mail-port" type="number" min="1" max="65535" value="${m.port}"></div></div>
      <div class="field"><label for="mail-from">From address</label><input required id="mail-from" type="email" value="${esc(m.from)}" placeholder="library@example.com"></div>
      <div class="field mail-login"><label for="mail-user">Username</label><input required id="mail-user" autocapitalize="none" spellcheck="false"></div>
      <div class="field"><label for="mail-pass">Password</label><div class="control"><input class="has-toggle" required id="mail-pass" type="password" autocomplete="new-password"><button type="button" class="reveal" aria-pressed="false" aria-controls="mail-pass">Show</button></div></div>
      ${status}<div class="form-actions"><button class="btn primary">Test and save</button><a href="${back[0]}" class="btn quiet">Cancel</a></div></form>`
    );
  }
  // Tests, with `button` busy meanwhile. Leaving the page drops the answer.
  function test(button, passed) {
    if (button.getAttribute("aria-disabled") === "true") return;
    const label = button.innerHTML,
      feedback = document.getElementById("mail-status");
    feedback.innerHTML = "";
    button.setAttribute("aria-disabled", "true");
    button.innerHTML = `${A.svg("busy", "spin")}Testing…`;
    A.say("Testing…");
    A.later(() => {
      if (!button.isConnected) return;
      button.removeAttribute("aria-disabled");
      button.innerHTML = label;
      if (!failure) return passed(feedback);
      feedback.innerHTML = `<p class="field-error" role="alert">${A.svg("alert")}${failure}</p>`;
      feedback.scrollIntoView({ block: "center" });
      if (sample === "test") failure = "";
    });
  }
  // A finished form leaves the history, so Back doesn't open it again.
  function finish(hash, message) {
    history.replaceState(null, "", hash);
    route();
    document.querySelector("main h1")?.focus({ preventScroll: true });
    window.scrollTo(0, 0);
    A.say(message);
  }
  document.addEventListener("change", (e) => {
    // Before the form checks it: a pasted name often brings a space.
    if (e.target.id === "mail-host") e.target.value = e.target.value.trim();
    if (e.target.id !== "mail-security") return;
    const port = document.getElementById("mail-port");
    if (Object.values(standardPorts).includes(port.value)) port.value = standardPorts[e.target.value];
  });
  document.addEventListener("input", (e) => {
    if (e.target.closest("#mail-form")) document.getElementById("mail-status").innerHTML = "";
  });
  document.addEventListener("submit", (e) => {
    if (e.target.id !== "mail-form") return;
    e.preventDefault();
    const value = (id) => e.target.elements.namedItem("mail-" + id).value;
    const settings = {
      host: value("host"),
      port: String(Number(value("port"))),
      encryption: value("security"),
      from: value("from"),
    };
    test(e.target.querySelector(".btn.primary"), () => {
      saved = settings;
      finish(smtp, "Mail server connected.");
    });
  });
  document.addEventListener("click", (e) => {
    const check = e.target.closest("#mail-test");
    if (check)
      test(check, (feedback) => {
        feedback.innerHTML = '<p class="hint">Connection successful.</p>';
        A.say("Connection successful.");
      });
    if (e.target.id === "mail-remove")
      A.askFirst({
        title: "Disconnect the mail server?",
        confirm: "Disconnect",
        body: "<p>Bosh won’t be able to send email until you connect a mail server again.</p>",
        onConfirm: () => {
          saved = null;
          finish(hub, "Mail server disconnected.");
        },
      });
  });
  window.boshMail = { section, page, connected: () => !!saved, example, links };
  addMock(
    "Mail server",
    `
    <a href="${smtp}">Mail server</a>
    <a href="?mail=test${smtp}">Connection fails once</a>
    <a href="?mail=on${smtp}">Connected mail server</a>
    <a href="?mail=environment${smtp}">Set by the server’s environment</a>
    <a href="?mail=down${smtp}">Connected, but can’t be reached</a>
    <a href="?mail=down${hub}">Can’t be reached, in Connections</a>
    <a href="?mail=refused${smtp}/edit">A replacement’s sign-in is refused</a>`,
  );
})();
