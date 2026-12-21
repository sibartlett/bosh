// Account email belongs to the account's main profile. All delivery is simulated.
(() => {
  const A = window.boshAdmin,
    H = window.boshHousehold,
    esc = escapeText;
  const sample = new URLSearchParams(location.search).get("email");
  const home = "#account/email";
  const owner = () => {
    const p = H.profiles[mock.profile.id];
    return p?.main ? H.accountOf(p.account) : null;
  };
  const address = (a) => (a.email ||= { verified: "", pending: "", sent: false });
  function example(a, state) {
    const e = address(a);
    if (["verified", "changing"].includes(state)) e.verified = "alex@example.com";
    if (["pending", "offline", "changing", "confirm", "expired", "failed"].includes(state)) {
      e.pending = "sam@example.com";
      e.sent = !["offline", "failed"].includes(state);
      e.failed = state === "failed";
      e.expired = state === "expired";
    }
  }
  if (sample && sample !== "offline") window.boshMail.example();
  const initialAccount = owner();
  if (sample && initialAccount) example(initialAccount, sample);
  // One-use handoff from the standalone setup and join mockups in this tab.
  try {
    const data = JSON.parse(sessionStorage.getItem("bosh-new-email"));
    sessionStorage.removeItem("bosh-new-email");
    if (data && initialAccount && initialAccount.id === data.account && typeof data.value === "string") {
      if (initialAccount.id === "joined") {
        if (typeof data.sign === "string" && data.sign) initialAccount.sign = data.sign;
        if (data.method === "sso") window.boshSignOn.SO.links.joined = { sso: "sam", ts: "", password: false };
        if (data.method === "ts")
          window.boshSignOn.SO.links.joined = { sso: "", ts: "sam@example.com", password: true };
      }
      const email = address(initialAccount);
      email.pending = data.value;
      if (data.mailed) window.boshMail.example();
      email.sent = data.mailed;
    }
  } catch {}
  const canVerify = (email) => email.pending && email.sent && !email.expired;
  let editing = null;
  const action = (id, label, style = "quiet") =>
    `<button type="button" class="btn ${style}" data-email-action="${id}">${label}</button>`;
  function section(a) {
    const e = address(a),
      online = window.boshMail.connected();
    const open = location.hash === home + "/verify";
    const active = e.verified ? `<p><strong>${esc(e.verified)}</strong> <span class="pill ok">Verified</span></p>` : "";
    let body;
    if (open) {
      body = canVerify(e)
        ? `<p>Verify <strong>${esc(e.pending)}</strong> for this account?</p>
        ${e.verified ? `<p class="hint">This replaces ${esc(e.verified)}.</p>` : ""}
        <div class="row-actions">${action("verify", "Verify email", "primary")}<a class="btn quiet" href="${home}">Cancel</a></div>`
        : `<p>This verification link has expired or was already used.</p><div class="row-actions">${e.pending && online ? action("send", "Send another link", "primary") : ""}<a class="btn secondary" href="${home}">Manage email</a></div>`;
    } else if (editing === a) {
      body = `<form id="ae-form" class="pw-form">
        <div class="field"><label for="ae-address">${e.verified ? "New email address" : "Email address"}</label>
        <input id="ae-address" type="email" required autocomplete="email" value="${esc(e.pending)}" aria-describedby="ae-note">
        <p class="hint" id="ae-note">${e.verified ? `${esc(e.verified)} stays active until you verify the new address.` : "You’ll still sign in with your sign-in name."}${online ? "" : " You can verify this address once a mail server is connected."}</p></div>
        <div class="form-actions"><button class="btn primary">${online ? "Send verification link" : "Save address"}</button>${action("cancel", "Cancel")}</div></form>`;
    } else {
      const note = !online
        ? "You can verify this address once a mail server is connected."
        : e.failed
          ? "Couldn’t send the verification email."
          : e.expired
            ? "The link expired. Request a new one."
            : e.sent
              ? "Check your inbox for a verification link."
              : "Send a link to verify this address.";
      body =
        (e.verified || e.pending
          ? active
          : `<p>${online ? "Add an address to receive email from Bosh." : "You can save an address now and verify it once a mail server is connected."}</p>`) +
        (e.pending
          ? `<p><strong>${esc(e.pending)}</strong> <span class="pill">Unverified</span></p>
        <p class="${online && e.failed ? "field-error" : "hint"}">${note}${e.verified ? " Your verified address stays active for now." : ""}</p>`
          : "") +
        `<div class="row-actions">
        ${e.pending && online ? action("send", e.failed ? "Try again" : e.sent ? "Send another link" : "Send verification link", "secondary") : ""}
        ${action("edit", e.pending ? "Edit pending address" : e.verified ? "Change address" : "Add email address", e.pending ? "quiet" : "secondary")}
        ${e.pending && e.verified ? action("discard", "Discard pending address…") : ""}
        ${e.pending || e.verified ? action("remove", e.pending && e.verified ? "Remove both addresses…" : "Remove address…", "quiet danger") : ""}</div>`;
    }
    return `<div id="ae-section" tabindex="-1">${body}<p role="status" class="hint" id="ae-feedback"></p></div>`;
  }
  function redraw(message = "") {
    const a = owner(),
      box = document.getElementById("ae-section");
    if (!a || !box) return;
    box.outerHTML = section(a);
    document.getElementById(editing === a ? "ae-address" : "ae-section").focus({ preventScroll: true });
    document.getElementById("ae-feedback").textContent = message;
  }
  function confirm(a, title, line, label, done, danger = false) {
    line = `<span class="ae-wrap">${line}</span>`;
    const finish = () => {
      if (a === owner() && document.getElementById("ae-section")) done();
    };
    if (window.boshSignOn.hasPassword(a)) window.boshSafety.confirmAsk(title, line, label, finish, danger);
    else
      A.askFirst({
        title,
        body: `<p>${line}</p>`,
        confirm: "Sign in again with " + esc(window.boshSignOn.SO.name),
        danger,
        onConfirm: finish,
      });
  }
  function send(e) {
    e.sent = window.boshMail.connected();
    e.expired = e.failed = false;
    return e.sent ? "Verification link sent." : "Address saved.";
  }
  document.addEventListener("submit", (ev) => {
    if (ev.target.id !== "ae-form") return;
    ev.preventDefault();
    const a = owner();
    if (!a) return;
    const e = address(a),
      input = ev.target.elements.namedItem("ae-address"),
      value = input.value.trim();
    if (value === e.verified || value === e.pending) {
      input.setCustomValidity("Enter a different email address.");
      input.reportValidity();
      input.oninput = () => input.setCustomValidity("");
      return;
    }
    confirm(a, "Confirm your email change", `Use ${esc(value)} for this account?`, "Confirm", () => {
      e.pending = value;
      editing = null;
      redraw(send(e));
    });
  });
  document.addEventListener("click", (ev) => {
    const button = ev.target.closest("#ae-section [data-email-action]");
    if (!button) return;
    const a = owner();
    if (!a) return;
    const e = address(a),
      act = button.dataset.emailAction;
    if (act === "edit" || act === "cancel") {
      editing = act === "edit" ? a : null;
      redraw();
      return;
    }
    if (act === "send") {
      if (location.hash === home + "/verify") {
        history.replaceState(null, "", home);
        route();
      }
      redraw(send(e));
      return;
    }
    if (act === "verify" && canVerify(e)) {
      e.verified = e.pending;
      e.pending = "";
      e.sent = false;
      history.replaceState(null, "", home);
      route();
      redraw();
      A.say("Email verified.");
      return;
    }
    if (act === "remove" || act === "discard") {
      const all = act === "remove";
      confirm(
        a,
        all ? "Remove email from this account?" : "Discard pending address?",
        all
          ? "Bosh will stop sending email to this account. Any pending verification link will stop working."
          : `Keep ${esc(e.verified)} and discard ${esc(e.pending)}?`,
        all ? "Remove email" : "Discard pending address",
        () => {
          a.email = { verified: all ? "" : e.verified, pending: "", sent: false };
          redraw(all ? "Email removed." : "Change canceled.");
        },
        true,
      );
    }
  });
  addEventListener("hashchange", () => {
    editing = null;
  });
  window.boshEmail = { section, example, verified: () => owner()?.email?.verified || "" };
  addMock(
    "Account email",
    `
    <a href="signin.html#setup/account">Owner setup</a>
    <a href="?email=offline${home}">No mail server</a>
    <a href="?email=pending${home}">Waiting for verification</a>
    <a href="?email=verified${home}">Verified email</a>
    <a href="?email=changing${home}">Changing email</a>
    <a href="?email=failed${home}">Verification failed to send</a>
    <a href="${home}/verify">Open the current sample verification link</a>
    <a href="?email=expired${home}/verify">Expired link</a>
    <a href="verification.html" target="_blank" rel="noopener">Sample verification email</a>`,
  );
})();
