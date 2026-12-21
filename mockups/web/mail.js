// A simulated connection. Only display settings survive a save.
(() => {
  const A = window.boshAdmin,
    esc = escapeText;
  const sample = new URLSearchParams(location.search).get("mail");
  const hub = "#settings/connections",
    smtp = hub + "/smtp";
  const standardPorts = { STARTTLS: "587", TLS: "465" };
  const defaults = { host: "", port: standardPorts.STARTTLS, encryption: "STARTTLS", from: "" };
  let saved = null;
  let failTest = sample === "test";
  const links = [];
  function example() {
    saved = { ...defaults, host: "smtp.example.com", from: "library@example.com" };
  }
  if (sample === "on") example();
  const status = '<p id="mail-status" role="status" class="hint"></p>';
  function section() {
    return `<section class="pb-section"><div class="pb-head"><h2>Mail server</h2></div>
      <p class="area-sub mail-from">${saved ? esc(saved.from) : "Connect an SMTP server for outgoing email."}</p>
      <div class="row-actions"><a class="btn secondary" href="${smtp}">${saved ? "Manage mail server" : "Set up email"}</a></div></section>`;
  }
  function page(origin = [hub, "Connections"]) {
    const replacing = saved && location.hash === smtp + "/edit";
    const back = replacing ? [smtp, "Mail server"] : origin;
    const head = A.areaHead("connections", {
      title: replacing ? "Replace mail server" : "Mail server",
      guide: null,
      back,
    });
    if (saved && !replacing)
      return (
        head +
        `<div class="inv-made">
      <dl class="facts"><div><dt>SMTP server</dt><dd>${esc(saved.host)}</dd></div>
      <div><dt>Port</dt><dd>${saved.port} · ${saved.encryption}</dd></div>
      <div><dt>From</dt><dd>${esc(saved.from)}</dd></div></dl>
      <div class="row-actions"><button class="btn secondary" id="mail-test">Test connection</button><a class="btn quiet" href="${smtp}/edit">Replace…</a><button class="btn quiet danger" id="mail-remove">Disconnect…</button></div>${status}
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
  function test() {
    const failed = failTest;
    failTest = false;
    const feedback = document.getElementById("mail-status");
    feedback.className = failed ? "field-error" : "hint";
    feedback.textContent = failed
      ? "Couldn’t connect. Check the server address and port, then try again."
      : "Connection successful.";
    return !failed;
  }
  document.addEventListener("change", (e) => {
    if (e.target.id !== "mail-security") return;
    const port = document.getElementById("mail-port");
    const previous = e.target.value === "TLS" ? "STARTTLS" : "TLS";
    if (port.value === standardPorts[previous]) port.value = standardPorts[e.target.value];
  });
  document.addEventListener("input", (e) => {
    if (e.target.closest("#mail-form")) document.getElementById("mail-status").textContent = "";
  });
  document.addEventListener("submit", (e) => {
    if (e.target.id !== "mail-form") return;
    e.preventDefault();
    if (!test()) {
      e.target.querySelector(".form-actions").scrollIntoView({ block: "center" });
      return;
    }
    const value = (id) => e.target.elements.namedItem("mail-" + id).value;
    saved = {
      host: value("host"),
      port: String(Number(value("port"))),
      encryption: value("security"),
      from: value("from"),
    };
    if (location.hash !== smtp) location.hash = smtp;
    else {
      route();
      document.querySelector("main h1")?.focus({ preventScroll: true });
      window.scrollTo(0, 0);
    }
    A.say("Mail server connected.");
  });
  document.addEventListener("click", (e) => {
    if (e.target.id === "mail-test") test();
    if (e.target.id === "mail-remove")
      A.askFirst({
        title: "Disconnect the mail server?",
        confirm: "Disconnect",
        body: "<p>Bosh won’t be able to send email until you connect a mail server again.</p>",
        onConfirm: () => {
          saved = null;
          location.hash = hub;
          A.say("Mail server disconnected.");
        },
      });
  });
  window.boshMail = { section, page, connected: () => !!saved, example, links };
  addMock(
    "Mail server",
    `
    <a href="${smtp}">Mail server</a>
    <a href="?mail=test${smtp}">Connection fails once</a>
    <a href="?mail=on${smtp}">Connected mail server</a>`,
  );
})();
