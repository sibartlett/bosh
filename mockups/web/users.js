// Settings → Users (phase 1b): the accounts and their profiles, one
// profile's role and limits, invitations, disabling and deleting, and the
// area's own settings (home accounts, and Sign-in: single sign-on and
// Tailscale, from sign-on.js). Loaded after household.js.
(() => {
  const A = window.boshAdmin,
    H = window.boshHousehold;
  const { svg } = A,
    esc = escapeText;
  const { accounts, profiles, accountOf, mainOf } = H;
  const view = document.querySelector("main");
  const U = {
    owner: true, // whether the person signed in is the owner (Simon), or another administrator (the mock's switch)
    filter: "all",
    query: "",
    twoStepAll: false,
    sso: false,
    invites: [
      {
        id: "inv-1",
        for: "Sam, next door",
        role: "member",
        libraries: ["library", "shows"],
        age: { how: "rating", country: "United Kingdom", rating: "15" },
        hide: ["Not for kids"],
        show: [],
        showOnly: false,
        home: false,
        made: "2026-11-24T19:40",
        expires: "2026-12-01",
        state: "waiting",
        by: "Simon",
      },
      {
        id: "inv-2",
        for: "Grandma",
        role: "member",
        libraries: "all",
        age: { how: "none" },
        hide: ["Scary"],
        show: [],
        showOnly: false,
        home: false,
        made: "2026-11-20T10:05",
        expires: "2026-11-27",
        state: "waiting",
        by: "Jordan",
      },
      {
        id: "inv-3",
        for: "Priya",
        role: "member",
        libraries: ["library", "kids-movies"],
        age: { how: "rating", country: "United States", rating: "R" },
        home: false,
        made: "2026-10-18T12:00",
        state: "used",
        used: "2026-10-20T18:31",
        usedBy: "priya.n",
        by: "Simon",
      },
      {
        id: "inv-4",
        for: "Old flatmate",
        role: "member",
        libraries: "all",
        age: { how: "none" },
        home: false,
        made: "2026-10-01T09:00",
        expires: "2026-10-08",
        state: "expired",
        by: "Simon",
      },
    ],
    made: null, // the invitation just made, its link shown once
    flash: "",
  };
  const ownerName = () => mainOf(accounts[0]).name;
  const viewerIsOwner = () => U.owner && mock.profile.id === "simon";
  const roleName = { owner: "Owner", admin: "Administrator", member: "Member" };
  const avatar = (p, size = "") =>
    `<span class="hh-avatar tone-${p.tone}${size ? " " + size : ""}" aria-hidden="true">${boshInitial(p.name)}</span>`;
  const seen = (s) => (s === "now" ? "Watching now" : A.cap(A.when(s)));
  // The invitation's link: at Bosh's address, with the address on this network beneath it
  // (address.js); before Bosh's address is set, only the latter.
  const invitePath = "/invite/K7QM-3XRP-9TWD-H4NB";
  const AA = () => window.boshAddress;
  const inviteLink = () => (AA().AD.way === "home" ? AA().LAN : `https://${AA().AD.name}`) + invitePath;
  // Single sign-on and Tailscale (sign-on.js, loaded after this file).
  const SO = () => window.boshSignOn;

  /* ---------- Tabs ---------- */

  function tabs(current) {
    const waiting = U.invites.filter((i) => i.state === "waiting").length;
    const t = [
      ["", "Accounts"],
      ["invitations", "Invitations", waiting],
      ["home", "Home network"],
      ["sign-in", "Sign-in"],
    ];
    return `<nav class="section-links lib-tabs" aria-label="Users sections">${t.map(([id, label, n]) => `<a href="#settings/users${id ? "/" + id : ""}"${id === current ? ' aria-current="page"' : ""}>${label}${n ? `<span class="tab-count calm">${n}</span>` : ""}</a>`).join("")}</nav>`;
  }
  const flash = () => {
    const f = U.flash;
    U.flash = "";
    return f ? `<p class="notice done flash" role="status">${svg("check")}<span>${f}</span></p>` : "";
  };

  /* ---------- Accounts ---------- */

  function filtered() {
    const q = U.query.trim().toLowerCase();
    const rank = (a) => (a.disabled ? 3 : mainOf(a).role === "owner" ? 0 : mainOf(a).role === "admin" ? 1 : 2);
    return accounts
      .filter(
        (a) =>
          U.filter === "all" ||
          (U.filter === "admins"
            ? ["owner", "admin"].includes(mainOf(a).role) && !a.disabled
            : U.filter === "away"
              ? !a.home && !a.disabled
              : U.filter === "no-two-step"
                ? window.boshSafety.lacksSecond(a)
                : !!a.disabled),
      )
      .filter((a) => !q || a.sign.includes(q) || a.profiles.some((id) => profiles[id].name.toLowerCase().includes(q)))
      .sort((a, b) => rank(a) - rank(b) || mainOf(a).name.localeCompare(mainOf(b).name));
  }
  // Account or profile: said where people choose between them.
  const kinds = () => `<div class="acct-kinds">
      <p>${svg("key")}<span><strong>An account</strong> is a person who signs in, with their own password. <a href="#settings/users/invitations/new">Invite them</a> to make one.</span></p>
      <p>${svg("users")}<span><strong>A profile</strong> is someone watching on an account, like a child on a parent's, with their own progress and limits. They don't sign in: add one with <span class="kbd-ish">${svg("plus")}Profile</span> on the account.</span></p>
    </div>`;
  // One row per account, for scanning: who, their role and whether they use two-step on the
  // first line; how they sign in, profiles, home and last seen on a quiet second line. The
  // rest (sessions, home's meaning, the danger zone) is on the account's page.
  function accountRow(a) {
    const m = mainOf(a),
      others = a.profiles.slice(1).map((id) => profiles[id]);
    const badges = a.disabled
      ? '<span class="pill away">Disabled</span>'
      : `${m.role !== "member" ? `<span class="pill role-${m.role}">${roleName[m.role]}</span>` : ""}${a.twoStep ? `<span class="pill two-step">${svg("lock")}Two-step</span>` : ""}`;
    const line = [
      `<span class="mono-ish">${esc(a.sign)}</span>`,
      a.profiles.length > 1 ? `${a.profiles.length} profiles` : "",
      a.home ? `<span class="acct-home">${svg("home")}Home network</span>` : "",
      a.disabled
        ? `Disabled since ${A.when(a.disabled + "T09:00")}`
        : a.seen === "now"
          ? '<span class="acct-now">Watching now</span>'
          : `Seen ${A.when(a.seen)}`,
    ]
      .filter(Boolean)
      .join(" · ");
    return `<li class="acct-row${a.disabled ? " is-disabled" : ""}"><a href="#settings/users/a/${a.id}" class="acct-link">
      <span class="acct-faces">${avatar(m)}${others
        .slice(0, 3)
        .map((p) => avatar(p, "small"))
        .join(
          "",
        )}${others.length > 3 ? `<span class="hh-avatar small more" aria-hidden="true">+${others.length - 3}</span>` : ""}</span>
      <span class="acct-who"><span class="acct-name"><strong>${esc(m.name)}</strong>${badges}</span><span class="acct-sign">${line}</span></span></a>${a.disabled ? '<span class="acct-add"></span>' : `<button type="button" class="btn quiet small acct-add" data-add-profile="${a.id}" aria-label="Add a profile to ${esc(possessive(m.name))} account">${svg("plus")}<span aria-hidden="true">Profile</span></button>`}</li>`;
  }
  function accountsPage() {
    const count = (k) =>
      accounts.filter((a) =>
        k === "admins"
          ? ["owner", "admin"].includes(mainOf(a).role) && !a.disabled
          : k === "away"
            ? !a.home && !a.disabled
            : k === "no-two-step"
              ? window.boshSafety.lacksSecond(a)
              : k === "disabled"
                ? !!a.disabled
                : true,
      ).length;
    const many = accounts.length > 8;
    // An option with no one in it is left out; if it was the one chosen, back to Everyone.
    // Three segments; the rarer views wait in More.
    const filters = [
      ["all", "Everyone"],
      ["admins", "Administrators"],
      ["no-two-step", "No second step"],
    ].filter(([k]) => k === "all" || count(k));
    const more = [
      ["away", "Away from home"],
      ["disabled", "Disabled"],
    ].filter(([k]) => count(k));
    if (![...filters, ...more].some(([k]) => k === U.filter)) U.filter = "all";
    const list = filtered();
    return `${A.areaHead("users", { extra: `<a class="btn primary" href="#settings/users/invitations/new">${svg("plus")}Invite someone</a>` })}${flash()}${tabs("")}
      ${kinds()}
      <div class="acct-tools">
        ${many ? `<div class="field acct-find"><label for="acct-q" class="adm-sr">Find an account</label><div class="control">${svg("search", "find-icon")}<input id="acct-q" type="search" placeholder="Find by name" value="${esc(U.query)}" autocomplete="off"></div></div>` : ""}
        <fieldset class="seg acct-filter"><legend class="adm-sr">Show</legend><div class="seg-track">${filters.map(([k, t]) => `<label><input type="radio" name="acct-filter" value="${k}"${U.filter === k ? " checked" : ""}><span>${t} <small>${count(k)}</small></span></label>`).join("")}</div></fieldset>
        ${more.length ? `<div class="field acct-more"><label for="acct-more" class="adm-sr">More ways to show accounts</label><div class="control"><select id="acct-more"><option value=""${more.some(([k]) => k === U.filter) ? "" : " selected"}>More</option>${more.map(([k, t]) => `<option value="${k}"${U.filter === k ? " selected" : ""}>${t} (${count(k)})</option>`).join("")}</select>${svg("down", "chev")}</div></div>` : ""}
      </div>
      <p class="acct-count" role="status">${list.length === accounts.length ? `${accounts.length} accounts, ${accounts.reduce((n, a) => n + a.profiles.length, 0)} profiles` : `${list.length} of ${accounts.length} accounts`}</p>
      ${list.length ? `<ul class="acct-list" aria-label="Accounts">${list.map(accountRow).join("")}</ul>` : `<div class="empty-line">${svg("search")}<p>No account matches “${esc(U.query)}”. <button type="button" class="link-btn" data-acct-clear>Show everyone</button></p></div>`}
      <div class="acct-foot"><button type="button" class="btn quiet" data-make-account>${svg("plus")}Make an account with a password</button><p class="hint">For someone who'd rather not use a link. They choose their own password when they first sign in.</p></div>`;
  }

  /* ---------- One account ---------- */

  function sessionsOf(a) {
    if (a.disabled) return [];
    return a.id === "simon"
      ? [
          ["Chrome on a Mac", "192.168.1.34", "now", "computer"],
          ["Safari on an iPhone", "203.0.113.42", "2026-11-24T07:55", "phone"],
          ["Infuse on Living Room Apple TV", "192.168.1.51", "2026-11-23T21:10", "app"],
          ["Home Assistant, with an app password", "192.168.1.20", "2026-11-24T06:00", "app"],
        ]
      : [["Firefox on Windows", a.home ? "192.168.1.23" : "198.51.100.7", a.seen, "computer"]];
  }
  function accountPage(id) {
    const a = accountOf(id);
    if (!a) return notFound();
    const m = mainOf(a),
      isOwnerAcct = m.role === "owner";
    const sess = sessionsOf(a);
    return `${A.areaHead("users", { title: m.name, back: ["#settings/users", "Users"] })}${flash()}
      <p class="acct-sub"><span class="pill role-${m.role}">${roleName[m.role]}</span>${a.disabled ? '<span class="pill away">Disabled</span>' : ""} Signs in as <span class="mono">${esc(a.sign)}</span> · since ${A.when(a.created + "T12:00")}${a.disabled ? "" : ` · ${seen(a.seen).toLowerCase()}`}</p>
      ${a.disabled ? `<div class="notice trouble" role="status">${svg("pause")}<div><p><strong>Disabled ${A.when(a.disabled + "T09:00")}.</strong> ${esc(m.name)} can't sign in, and nothing of theirs was removed.</p><button type="button" class="btn secondary" data-enable="${a.id}">Enable the account</button></div></div>` : ""}
      <section class="pb-section" aria-labelledby="ap-h">
        <div class="pb-head"><h2 id="ap-h">Profiles</h2></div>
        <ul class="prof-list">${a.profiles.map((pid) => profileRow(pid)).join("")}</ul>
        ${a.profiles.length < 50 ? `<button type="button" class="btn quiet" data-add-profile="${a.id}">${svg("plus")}Add a profile</button>` : ""}
      </section>
      <section class="pb-section" aria-labelledby="as-h">
        <div class="pb-head"><h2 id="as-h">Signing in</h2></div>
        <dl class="facts">
          <div><dt>Sign-in name</dt><dd class="mono">${esc(a.sign)}</dd></div>
          <div><dt>Two-step sign-in</dt><dd>${window.boshSafety.accountFact(a)}</dd></div>
          <div><dt>Password</dt><dd>${SO().hasPassword(a) ? "" : `<span class="acct-nopw">None${SO().through(a) ? `: signs in with ${esc(SO().SO.name)}` : ""}</span>`}<button type="button" class="btn secondary small" data-reset-pw="${a.id}"${a.disabled ? ' aria-disabled="true"' : ""}>${SO().hasPassword(a) ? "Set a new password…" : "Set a password…"}</button></dd></div>
          ${SO().accountFacts(a)}
        </dl>
      </section>
      <section class="pb-section" aria-labelledby="ah-h">
        <div class="pb-head"><h2 id="ah-h">Home</h2><span class="saved-note" id="saved-home" hidden>${svg("check")}Saved</span></div>
        <div class="switch-row${isOwnerAcct ? " is-locked" : ""}"><label class="switch" for="acct-home"><input type="checkbox" role="switch" id="acct-home" data-home="${a.id}"${a.home ? " checked" : ""}${isOwnerAcct ? " disabled" : ""} aria-describedby="acct-home-desc"><span class="track" aria-hidden="true"></span><span class="switch-label">Lives here</span></label><p class="hint" id="acct-home-desc">${isOwnerAcct ? "The owner's account always is." : "Its profiles can cast to the TVs and speakers on the home network. Friends elsewhere don't need it."}</p></div>
      </section>
      ${
        sess.length
          ? `<section class="pb-section" aria-labelledby="ass-h">
        <div class="pb-head"><h2 id="ass-h">Signed in on</h2></div>
        <ul class="sess-list">${sess.map(([dev, where, last, kind], i) => `<li id="as-${i}">${svg(kind === "app" ? "chip" : kind)}<span class="sess-text"><strong>${esc(dev)}</strong><small>${window.boshPlaces.line(where)} · ${last === "now" ? "in use now" : "last used " + A.when(last)}</small></span><button type="button" class="btn quiet small" data-end-sess="as-${i}" aria-label="Sign out ${esc(dev)}">Sign out</button></li>`).join("")}</ul>
        <button type="button" class="btn secondary" data-signout-all="${a.id}">Sign out everywhere</button>
        ${window.boshPlaces.credit(sess.map((x) => x[1]))}
      </section>`
          : ""
      }
      ${
        isOwnerAcct
          ? `<section class="danger-zone" aria-labelledby="az-h"><h2 id="az-h">Disabling and deleting</h2><p>The owner's account can't be disabled or deleted. ${viewerIsOwner() ? "To leave, hand ownership to an administrator first, from their profile." : ""}</p></section>`
          : `<section class="danger-zone" aria-labelledby="az-h"><h2 id="az-h">Disabling and deleting</h2>
        ${a.disabled ? "" : `<p>Disabling signs ${esc(m.name)} out everywhere at once and keeps them out until it's enabled again. Nothing is removed.</p><button type="button" class="btn secondary" data-disable="${a.id}">${svg("pause")}Disable…</button>`}
        <p>Deleting removes the account, its ${a.profiles.length === 1 ? "profile" : `${a.profiles.length} profiles`} and everything they kept.</p><button type="button" class="btn danger" data-delete-acct="${a.id}">Delete the account…</button></section>`
      }`;
  }
  function profileRow(pid) {
    const p = profiles[pid];
    const facts =
      p.role !== "member"
        ? p.role === "owner"
          ? "Everything, and makes administrators"
          : "Everything, and Settings"
        : H.short(pid);
    return `<li><a class="prof-row" href="#settings/users/a/${p.account}/${pid}">${avatar(p, "mid")}<span class="prof-text"><strong>${esc(p.name)}${p.main ? '<span class="prof-main">Main profile</span>' : ""}</strong><small>${roleName[p.role]}${p.pin ? " · PIN" : ""} · ${esc(facts)}</small></span>${svg("right", "nav-go")}</a></li>`;
  }

  /* ---------- One profile: role and limits ---------- */

  function profilePage(aid, pid, slug) {
    const a = accountOf(aid),
      p = profiles[pid];
    if (!a || !p || p.account !== aid) return notFound();
    const tab = H.use(pid, slug, `#settings/users/a/${aid}/${pid}`);
    const m = mainOf(a),
      canRole = viewerIsOwner() && p.role !== "owner";
    // Narrow, never widen: a profile can't be an administrator over a main profile that isn't one.
    const noAdmin = !p.main && m.role === "member" && p.role !== "admin";
    const roleBlock = `<section class="pb-section" aria-labelledby="pr-h">
      <div class="pb-head"><h2 id="pr-h">Role</h2><span class="saved-note" id="saved-role" hidden>${svg("check")}Saved</span></div>
      ${
        p.role === "owner"
          ? `<p class="area-sub">${esc(p.name)} owns this server: everything an administrator does, and making administrators. There's one owner.</p>`
          : `<fieldset class="seg role-seg"><legend>${esc(p.name)} is</legend><div class="seg-track">
          ${[
            ["member", "Member"],
            ["admin", "Administrator"],
          ]
            .map(
              ([v, t]) =>
                `<label><input type="radio" name="prof-role" value="${v}"${p.role === v ? " checked" : ""}${canRole && !(noAdmin && v === "admin") ? "" : " disabled"}><span>${t}</span></label>`,
            )
            .join("")}</div></fieldset>
        <p class="hint role-hint">${canRole && noAdmin ? `Watches what its limits allow. ${esc(p.name)} can't be an administrator while ${esc(m.name)}, the account's main profile, is a member.` : canRole ? (p.role === "admin" ? "Manages libraries, accounts and the server, and sees everyone's activity. Administrators have no limits." : "Watches what its limits allow.") : `Only ${esc(ownerName())}, the owner, makes or unmakes administrators.`}</p>
        ${p.role === "admin" && viewerIsOwner() && p.main ? `<div class="hand-over"><p><strong>Hand ownership to ${esc(p.name)}.</strong> ${esc(p.name)} becomes the owner, and you stay an administrator. It asks for your password.</p><button type="button" class="btn secondary" data-hand-over="${pid}">Hand over ownership…</button></div>` : ""}`
      }
    </section>`;
    const pinBlock = `<section class="pb-section" aria-labelledby="pp-h"><div class="pb-head"><h2 id="pp-h">PIN</h2></div>
      <p class="area-sub">${p.pin ? `${esc(p.name)} has a PIN, asked when someone switches to this profile from one that sees less${p.main ? "" : `, never from ${esc(m.name)}, the main profile`}.` : `No PIN. Anyone signed in to ${esc(possessive(m.name))} account can switch to ${esc(p.name)}.`}${p.main ? "" : ` Only ${esc(p.name)} or ${esc(m.name)} sets it.`}</p>
      ${p.pin ? `<button type="button" class="btn secondary" data-clear-pin="${pid}">Remove the PIN…</button>` : ""}</section>`;
    const back = ["#settings/users/a/" + aid, esc(`${possessive(m.name)} account`)];
    const guide = p.role !== "member" || tab === "profile" ? "users" : tab === "can-do" ? "can-do" : "sees";
    const head = A.areaHead("users", { title: p.name, back, guide });
    const sub = `<p class="acct-sub"><span class="pill role-${p.role}">${roleName[p.role]}</span> ${p.main ? "Main profile" : "A profile"} of <a href="#settings/users/a/${aid}">${esc(possessive(m.name))} account</a> (<span class="mono">${esc(a.sign)}</span>)</p>`;
    const danger = p.main
      ? ""
      : `<section class="danger-zone" aria-labelledby="pz-h"><h2 id="pz-h">Deleting</h2><p>Deleting ${esc(p.name)} removes its progress, ratings, My List, history and playlists. The account and its other profiles stay.</p><button type="button" class="btn danger" data-delete-prof="${pid}">Delete ${esc(p.name)}…</button></section>`;
    if (p.role !== "member")
      return `${head}${flash()}${sub}${roleBlock}${p.role === "admin" ? `<div class="notice trouble">${svg("alert")}<p>Administrators see every library and every rating: limits don't apply. Make ${esc(p.name)} a member to set them.</p></div>` : ""}${pinBlock}${danger}`;
    return `${head}${flash()}${sub}
      ${H.tabsNav(pid)}
      <div class="limits-page" data-tab="${tab || "sees"}">
        <div class="limits-main">${tab === "profile" ? `${roleBlock}${pinBlock}${danger}` : `<div id="lim-host">${H.editor(pid)}</div>`}</div>
        <div class="limits-side" id="seen-panel-host">${H.seenPanel(pid)}</div>
      </div>`;
  }

  /* ---------- Invitations ---------- */

  const ageText = (age) =>
    age.how === "none"
      ? "No age limit"
      : age.how === "age"
        ? `Up to age ${age.age}`
        : `Up to ${age.rating} (${H.systems[age.country].short})`;
  const libsText = (l) => (l === "all" ? "Every library" : l.map(H.libName).join(", "));
  const quoted = (a) => a.map((x) => `“${x}”`).join(", ");
  const lblText = (i) =>
    [
      i.hide?.length ? `Hides ${quoted(i.hide)}` : "",
      i.show?.length && (i.showOnly || i.age.how !== "none")
        ? `${i.showOnly ? "Shows only" : "Shows"} ${quoted(i.show)}`
        : "",
    ]
      .filter(Boolean)
      .join(" · ");
  const lblHtml = (i) => A.namesIn(esc(lblText(i)), [...(i.hide ?? []), ...(i.show ?? [])]);
  const mail = window.boshMail;
  const emailProblem = "Enter an email address like name@example.com, or leave it blank.";
  mail.links.push('<a class="btn secondary" href="#settings/users/invitations/new">Invite someone</a>');
  const sample = new URLSearchParams(location.search).get("mail");
  let nextSend = ["failed", "limited", "unknown"].includes(sample) ? sample : "sent";
  function sendInvitation() {
    const result = nextSend;
    // Trying again works after a failure, or once the limit has passed.
    if (result !== "unknown") nextSend = "sent";
    return result;
  }
  const createLabel = () => (mail.connected() && draft().recipient ? "Send invitation" : "Make the invitation");

  const sentStatus = {
    sent: "Email sent",
    failed: "Email not sent",
    limited: "Email limit reached",
    unknown: "Email status unknown",
  };
  const canManageInvite = (invite) => invite.state === "waiting" && (invite.role !== "admin" || viewerIsOwner());
  function invitationsPage() {
    const waiting = U.invites.filter((i) => i.state === "waiting"),
      done = U.invites.filter((i) => i.state !== "waiting");
    const row = (i) => `<li class="inv-row is-${i.state}" id="${i.id}">
      <div class="inv-main"><strong>${i.for ? esc(i.for) : `Invitation #${i.number}`}</strong>${canManageInvite(i) && i.recipient ? `<small class="inv-recipient">${esc(i.recipient)}</small>` : ""}<small>${roleName[i.role]} · ${esc(libsText(i.libraries))} · ${esc(ageText(i.age))}${lblText(i) ? ` · ${lblHtml(i)}` : ""}${i.home ? " · Home" : ""}</small></div>
      <div class="inv-state">${i.state === "waiting" ? `<span class="pill ok">Waiting</span><small>Until ${A.when(i.expires + "T23:59")}</small>` : i.state === "used" ? `<span class="pill">Used</span><small>By <span class="mono">${esc(i.usedBy)}</span>, ${A.when(i.used)}</small>` : i.state === "withdrawn" ? `<span class="pill">Withdrawn</span><small>${A.when(i.withdrawn)}</small>` : `<span class="pill">Expired</span><small>${A.when(i.expires + "T23:59")}</small>`}${i.delivery ? `<small>${sentStatus[i.delivery]}</small>` : ""}</div>
      <div class="inv-act">${canManageInvite(i) ? `<button type="button" class="btn quiet small" data-withdraw="${i.id}">Withdraw…</button>` : ""}</div>
      <p class="inv-by">Made by ${esc(i.by)} ${A.when(i.made)}</p></li>`;
    return `${A.areaHead("users", { extra: `<a class="btn primary" href="#settings/users/invitations/new">${svg("plus")}Invite someone</a>` })}${flash()}${tabs("invitations")}
      <p class="area-sub inv-lede">Each invitation lets one person make an account.</p>
      <section aria-labelledby="inv-w-h"><h2 class="inv-h" id="inv-w-h">Waiting <small>${waiting.length}</small></h2>
        ${waiting.length ? `<ul class="inv-list">${waiting.map(row).join("")}</ul>` : '<p class="empty-line">No invitation is waiting.</p>'}</section>
      ${done.length ? `<details class="inv-done"><summary><h2 class="inv-h">Used, expired and withdrawn <small>${done.length}</small></h2>${svg("down", "chev")}</summary><ul class="inv-list">${done.map(row).join("")}</ul></details>` : ""}`;
  }
  function draft() {
    U.draft ||= {
      recipient: "",
      for: "",
      role: "member",
      libraries: "all",
      libs: ["library", "kids-movies", "shows"],
      ageHow: "none",
      country: "United Kingdom",
      rating: "15",
      age: 12,
      hide: [],
      show: [],
      showOnly: false,
      home: false,
      expires: "7",
    };
    // Only the owner invites administrators, and who's the owner can change meanwhile.
    if (U.draft.role === "admin" && !viewerIsOwner()) U.draft.role = "member";
    return U.draft;
  }
  function newInvitePage() {
    if (U.made) return madePage();
    const d = draft();
    return `${A.areaHead("users", { title: "Invite someone", back: ["#settings/users/invitations", "Invitations"] })}
      <form class="inv-form" id="inv-form" novalidate>
        <p class="area-sub">This makes a new account. Choose what this person can watch when they join.</p>
        <div class="notice inv-or">${svg("users")}<div><p><strong>Someone who'll watch on an account that's already here?</strong> Add a profile to their account.</p>
          <div class="inv-or-row"><div class="field"><label for="inv-or-acct" class="adm-sr">Account</label><div class="control"><select id="inv-or-acct">${accounts
            .filter((a) => !a.disabled)
            .map((a) => `<option value="${a.id}">${esc(possessive(mainOf(a).name))} account</option>`)
            .join(
              "",
            )}</select>${svg("down", "chev")}</div></div><button type="button" class="btn secondary" data-add-profile-from="inv-or-acct">${svg("plus")}Add a profile…</button></div></div></div>
        <div class="field"><label for="inv-for">Who it's for <span class="optional">(optional)</span></label><input id="inv-for" value="${esc(d.for)}" autocomplete="off" aria-describedby="inv-for-hint"><p class="hint" id="inv-for-hint">Only you and other administrators see it, in the list of invitations.</p></div>
        <fieldset class="seg"><legend>Role</legend><div class="seg-track">${[
          ["member", "Member"],
          ["admin", "Administrator"],
        ]
          .map(
            ([v, t]) =>
              `<label><input type="radio" name="inv-role" value="${v}"${d.role === v ? " checked" : ""}${v === "admin" && !viewerIsOwner() ? " disabled" : ""}><span>${t}</span></label>`,
          )
          .join("")}</div></fieldset>
        ${viewerIsOwner() ? "" : `<p class="hint">Only ${esc(ownerName())}, the owner, invites administrators.</p>`}
        ${
          d.role === "member"
            ? `<fieldset class="choice"><legend>Libraries</legend>
          <label><input type="radio" name="inv-libs" value="all"${d.libraries === "all" ? " checked" : ""}><span>Every library<small>And new ones as they're added</small></span></label>
          <label><input type="radio" name="inv-libs" value="some"${d.libraries !== "all" ? " checked" : ""}><span>Only these</span></label>
          <ul class="lim-lib-list">${serverSample.libraries.map((l) => `<li><label><input type="checkbox" data-inv-lib="${l.id}"${d.libraries === "all" || d.libs.includes(l.id) ? " checked" : ""}${d.libraries === "all" ? " disabled" : ""}><span>${esc(l.name)}</span></label></li>`).join("")}</ul></fieldset>
        <fieldset class="seg"><legend>Age limit</legend><div class="seg-track">${[
          ["none", "No limit"],
          ["rating", "A rating"],
          ["age", "An age"],
        ]
          .map(
            ([v, t]) =>
              `<label><input type="radio" name="inv-age" value="${v}"${d.ageHow === v ? " checked" : ""}><span>${t}</span></label>`,
          )
          .join("")}</div></fieldset>
        ${
          d.ageHow === "rating"
            ? `<div class="row lim-row"><div class="field"><label for="inv-country">Ratings of</label><div class="control"><select id="inv-country">${Object.keys(
                H.systems,
              )
                .map((c) => `<option${c === d.country ? " selected" : ""}>${c}</option>`)
                .join(
                  "",
                )}</select>${svg("down", "chev")}</div></div><div class="field grow"><label for="inv-rating">Up to</label><div class="control"><select id="inv-rating">${d.rating ? "" : `<option value="">Choose…</option>`}${H.systems[d.country].ratings.map(([r, , m]) => `<option value="${r}"${r === d.rating ? " selected" : ""}>${r}: ${m}</option>`).join("")}</select>${svg("down", "chev")}</div>${d.rating ? "" : `<p class="hint">Up to age ${d.held}</p>`}</div></div>`
            : ""
        }
        ${d.ageHow === "age" ? `<div class="field num"><label for="inv-agen">Age</label><div class="stepper"><button type="button" data-inv-age="-1" aria-label="Younger">${svg("minus")}</button><input id="inv-agen" type="number" inputmode="numeric" min="0" max="21" value="${d.age}"><button type="button" data-inv-age="1" aria-label="Older">${svg("plus")}</button></div></div>` : ""}
        <p class="hint">A birthday that grows the limit can be set once they've joined.</p>
        ${H.labelsBlock({ scope: "inv", key: "new", l: d, T: null, subj: null, hasAge: d.ageHow !== "none" })}`
            : `<p class="hint">Administrators see every library and every rating.</p>`
        }
        <div class="switch-row"><label class="switch" for="inv-home"><input type="checkbox" role="switch" id="inv-home"${d.home ? " checked" : ""} aria-describedby="inv-home-desc"><span class="track" aria-hidden="true"></span><span class="switch-label">Lives here</span></label><p class="hint" id="inv-home-desc">Can cast to the TVs and speakers on the home network.</p></div>
        <div class="field inv-exp"><label for="inv-exp">Works until</label><div class="control"><select id="inv-exp">${[
          ["1", "Tomorrow"],
          ["7", "In a week (December 1)"],
          ["30", "In 30 days (December 24)"],
        ]
          .map(([v, t]) => `<option value="${v}"${d.expires === v ? " selected" : ""}>${t}</option>`)
          .join(
            "",
          )}</select>${svg("down", "chev")}</div><p class="hint">Or until it's used once, whichever comes first.</p></div>
        ${
          mail.connected()
            ? `<div class="field"><label for="inv-email">Email address <span class="optional">(optional)</span></label>
        <input type="email" id="inv-email" autocomplete="off" value="${esc(d.recipient)}" aria-describedby="inv-email-help">
        <p class="hint" id="inv-email-help">Leave blank to share the link yourself.${["home", "lan"].includes(AA().AD.way) ? " The recipient must be connected to your home network to accept this invitation." : AA().AD.way === "tailscale" ? " This link requires access to your Tailscale network." : ""}</p></div>`
            : ""
        }
        <div class="form-actions"><button class="btn primary" id="inv-create">${createLabel()}</button><a class="btn quiet" href="#settings/users/invitations">Cancel</a></div>
      </form>`;
  }
  function deliveryResult(i) {
    if (!i.delivery) return `<p class="lede">Share this link before ${A.when(i.expires + "T23:59")}.</p>`;
    if (i.delivery === "sent")
      return `<p class="lede">The mail server accepted the invitation for <strong>${esc(i.recipient)}</strong>.</p>`;
    if (i.delivery === "unknown")
      return `<div class="notice trouble">${svg("alert")}<p><strong>The mail server didn’t confirm the send.</strong> Check with the recipient before sharing the link yourself.</p></div>`;
    return `<div class="notice trouble">${svg("alert")}<div><p><strong>Email not sent.</strong></p>
    <p>${i.delivery === "limited" ? "You’ve reached the email limit. Try again in a minute or copy the link below." : `Try sending to ${esc(i.recipient)} again or copy the link below.`}</p>
    <button class="btn secondary" type="button" id="inv-retry">Try again</button></div></div>`;
  }
  const madeTitle = (i) => (i.delivery === "sent" ? "Invitation sent" : "Invitation made");
  function madePage() {
    const i = U.made;
    return `${A.areaHead("users", { title: madeTitle(i), back: ["#settings/users/invitations", "Invitations"] })}
      <div class="inv-made">
        ${deliveryResult(i)}
        ${i.for ? "" : `<p class="hint">Listed as Invitation #${i.number}.</p>`}
        ${i.delivery ? `<p class="hint">Works once, until ${A.when(i.expires + "T23:59")}.</p>` : ""}
        <div class="field"><label for="inv-link">Invitation link</label><div class="copy-row"><input id="inv-link" class="mono" readonly value="${inviteLink()}"><button type="button" class="btn secondary" data-copy="inv-link">${svg("copy")}Copy</button></div>
          <p class="hint copy-said" id="copy-said" role="status"></p>
          ${AA().AD.way === "home" ? "" : AA().addresses({ path: invitePath, purpose: "Works only on your home network", page: true })}</div>
        <div class="notice trouble">${svg("alert")}<p><strong>This is the only time the link is shown.</strong> Copy it now. If it’s lost, withdraw this invitation and make another.</p></div>
        <dl class="facts"><div><dt>They start as</dt><dd>${roleName[i.role]}</dd></div><div><dt>Libraries</dt><dd>${esc(libsText(i.libraries))}</dd></div><div><dt>Age limit</dt><dd>${esc(ageText(i.age))}</dd></div>${i.role === "admin" ? "" : `<div><dt>Labels</dt><dd>${lblHtml(i) || "None"}</dd></div>`}<div><dt>Home</dt><dd>${i.home ? "Yes" : "No"}</dd></div></dl>
        <div class="form-actions"><a class="btn primary" href="#settings/users/invitations" data-made-done>Done</a></div>
      </div>`;
  }

  /* ---------- Home network ---------- */

  function homePage() {
    return `${A.areaHead("users")}${flash()}${tabs("home")}
      <section class="pb-section" aria-labelledby="si-home-h">
        <div class="pb-head"><h2 id="si-home-h">Home accounts</h2><span class="saved-note" id="saved-homes" hidden>${svg("check")}Saved</span></div>
        <p class="area-sub">The household living with the server. Their profiles cast to the TVs and speakers on the home network; friends elsewhere don't.</p>
        <ul class="home-list">${accounts
          .filter((a) => !a.disabled)
          .map((a) => {
            const m = mainOf(a),
              locked = m.role === "owner";
            return `<li><label class="switch" for="home-${a.id}"><input type="checkbox" role="switch" id="home-${a.id}" data-home="${a.id}"${a.home ? " checked" : ""}${locked ? " disabled" : ""}><span class="track" aria-hidden="true"></span><span class="switch-label">${avatar(m, "small")}${esc(m.name)}${locked ? " <small>(the owner, always)</small>" : ""}</span></label></li>`;
          })
          .join("")}</ul>
      </section>`;
  }

  const notFound = () =>
    `${A.areaHead("users", { title: "Nobody by that name", back: ["#settings/users", "Users"] })}<p class="area-sub">That account or profile isn't here. It may have been deleted.</p>`;

  /* ---------- Routing ---------- */

  function page(parts) {
    const [, , sub, x, y, slug] = parts;
    if (!sub) return accountsPage();
    if (sub === "invitations") return x === "new" ? newInvitePage() : invitationsPage();
    if (sub === "home") return homePage();
    if (sub === "sign-in")
      // Only the owner sets the provider up or changes it; others see the tab.
      return x === "provider" && SO().isOwner()
        ? `${A.areaHead("users", { guide: "sign-in", title: SO().SO.provider === "none" ? "Set up single sign-on" : "Change single sign-on", back: ["#settings/users/sign-in", "Sign-in"] })}${SO().providerForm()}`
        : `${A.areaHead("users", { guide: "sign-in" })}${flash()}${tabs("sign-in")}${window.boshSafety.settingsSections()}${SO().settingsPage()}${window.boshSafety.passwordSection()}`;
    if (sub === "a") return y ? profilePage(x, y, slug) : accountPage(x);
    return notFound();
  }
  function title(parts) {
    const [, , sub, x, y] = parts;
    if (sub === "invitations") {
      if (x !== "new") return "Invitations";
      return U.made ? madeTitle(U.made) : "Invite someone";
    }
    if (sub === "sign-in") return x === "provider" ? "Single sign-on" : "Sign-in";
    if (sub === "a") return y ? profiles[y]?.name : mainOf(accountOf(x) || accounts[0]).name;
    return "Users";
  }
  window.boshAreas ||= {};
  window.boshAreas.users = { page, title };

  /* ---------- Events ---------- */

  const rerender = (focus) => {
    route();
    if (focus) view.querySelector(focus)?.focus();
  };
  const savedMark = (id) => {
    const m = document.getElementById(id);
    if (m) m.hidden = false;
  };
  document.addEventListener("input", (e) => {
    if (e.target.id === "inv-email") {
      draft().recipient = e.target.value;
      document.getElementById("inv-create").textContent = createLabel();
    }
    if (e.target.id === "acct-q") {
      U.query = e.target.value;
      const at = e.target.selectionStart;
      rerender("#acct-q");
      const q = view.querySelector("#acct-q");
      q?.setSelectionRange(at, at);
    }
  });
  document.addEventListener("change", (e) => {
    const t = e.target;
    if (t.name === "acct-filter") {
      U.filter = t.value;
      return rerender(`[name=acct-filter][value=${t.value}]`);
    }
    if (t.id === "acct-more") {
      U.filter = t.value || "all";
      return rerender("#acct-more");
    }
    if (t.dataset.home) {
      accountOf(t.dataset.home).home = t.checked;
      savedMark(t.id === "acct-home" ? "saved-home" : "saved-homes");
      A.say(
        `${mainOf(accountOf(t.dataset.home)).name} ${t.checked ? "lives here: casting is on" : "no longer casts to home devices"}. Saved.`,
      );
      return;
    }
    if (t.name === "prof-role") {
      const pid = location.hash.split("/")[4],
        p = profiles[pid];
      if (t.value === "admin") {
        t.checked = false;
        view.querySelector("[name=prof-role][value=member]").checked = true;
        A.askFirst({
          title: `Make ${esc(p.name)} an administrator?`,
          danger: false,
          confirm: "Make an administrator",
          body: `<p>${esc(p.name)} will manage libraries, accounts and the server, see everyone's activity, and see every library and rating: ${esc(possessive(p.name))} limits stop applying.</p><p>Opening Settings will ask for ${esc(possessive(mainOf(accountOf(p.account)).name))} password${p.main ? "" : " as well as the PIN"}. You can undo this.</p>`,
          onConfirm: () => {
            p.role = "admin";
            U.flash = `${esc(p.name)} is an administrator.`;
            rerender("h1");
          },
        });
      } else {
        p.role = "member";
        p.limits ||= H.limits({}, !!p.main);
        U.flash = `${esc(p.name)} is a member again, with the limits below.`;
        // Its limits are on Sees, the profile's own address, where focus goes.
        const at = location.hash.split("/").slice(0, 5).join("/");
        if (location.hash !== at) location.hash = at;
        else rerender(".lim-tabs [aria-current]");
      }
      return;
    }
    // The invitation form keeps its draft as it changes.
    if (t.closest("#inv-form")) {
      const d = draft();
      if (t.id === "inv-for") d.for = t.value;
      if (t.name === "inv-role") d.role = t.value;
      if (t.name === "inv-libs") d.libraries = t.value === "all" ? "all" : d.libs;
      if (t.name === "inv-libs" || t.dataset.invLib) document.getElementById("inv-libs-error")?.remove();
      if (t.dataset.invLib) {
        d.libs = t.checked ? [...new Set([...d.libs, t.dataset.invLib])] : d.libs.filter((x) => x !== t.dataset.invLib);
        d.libraries = d.libs;
      }
      if (t.name === "inv-age") {
        // Set another way, it holds to the same age.
        if (d.ageHow === "rating") d.age = H.ratingAge(d) ?? d.held;
        if (d.ageHow === "age" && H.ratingAge(d) !== d.age) {
          H.toRating(d, H.ratingAt(d.age, d.country));
          d.held = d.age;
        }
        d.ageHow = t.value;
      }
      if (t.id === "inv-country") H.toCountry(d, t.value);
      if (t.id === "inv-rating") H.toRating(d, t.value);
      if (t.id === "inv-agen") d.age = Math.max(0, Math.min(21, Number(t.value) || 0));
      if (t.id === "inv-home") d.home = t.checked;
      if (t.id === "inv-exp") d.expires = t.value;
      if (["inv-role", "inv-libs", "inv-age"].includes(t.name) || t.id === "inv-country")
        rerender(t.name ? `[name=${t.name}][value=${t.value}]` : "#" + t.id);
    }
  });
  document.addEventListener("submit", (e) => {
    if (e.target.id !== "inv-form") return;
    e.preventDefault();
    const d = draft();
    const email = e.target.elements.namedItem("inv-email");
    document.getElementById("inv-libs-error")?.remove();
    A.clearErrors(e.target);
    if (d.role === "member" && d.libraries !== "all" && !d.libs.length) {
      const list = e.target.querySelector(".lim-lib-list");
      list.insertAdjacentHTML(
        "afterend",
        `<p class="field-error" id="inv-libs-error" role="alert">${svg("alert")}Choose at least one library.</p>`,
      );
      list.querySelector("input").focus();
      return;
    }
    if (email && !email.validity.valid) return A.fieldError(email, emailProblem);
    const recipient = email?.value || "";
    const age =
      d.role === "admin" || d.ageHow === "none"
        ? { how: "none" }
        : d.ageHow === "age" || !d.rating
          ? { how: "age", age: d.ageHow === "age" ? d.age : d.held }
          : { how: "rating", country: d.country, rating: d.rating };
    U.made = {
      recipient,
      delivery: recipient ? sendInvitation() : null,
      number: U.invites.length + 1,
      id: "inv-" + Date.now(),
      for: d.for.trim(),
      role: d.role,
      libraries: d.role === "admin" ? "all" : d.libraries,
      age,
      hide: d.role === "admin" ? [] : [...d.hide],
      show: d.role === "admin" ? [] : [...d.show],
      showOnly: d.role !== "admin" && d.showOnly,
      home: d.home,
      made: "2026-11-24T10:00",
      expires: { 1: "2026-11-25", 7: "2026-12-01", 30: "2026-12-24" }[d.expires],
      state: "waiting",
      by: mock.profile.name,
    };
    U.invites.unshift(U.made);
    U.draft = null;
    rerender("h1");
    A.say(sentStatus[U.made.delivery] || "Invitation made. Copy its link now.");
  });
  document.addEventListener("click", (e) => {
    const t = e.target;
    if (t.id === "inv-retry" && U.made) {
      U.made.delivery = sendInvitation();
      rerender("h1");
      A.say(sentStatus[U.made.delivery]);
      return;
    }
    if (t.closest("[data-acct-clear]")) {
      U.query = "";
      U.filter = "all";
      return rerender("#acct-q");
    }
    if (t.closest("[data-made-done]")) {
      U.made = null;
      U.flash = "The invitation is waiting.";
      return;
    }
    const copy = t.closest("[data-copy]");
    if (copy) {
      const input = document.getElementById(copy.dataset.copy);
      input.select();
      navigator.clipboard?.writeText(input.value).catch(() => {});
      document.getElementById("copy-said").textContent = "Copied.";
      return;
    }
    const step = t.closest("[data-inv-age]");
    if (step) {
      const d = draft();
      d.age = Math.max(0, Math.min(21, d.age + Number(step.dataset.invAge)));
      return rerender(`[data-inv-age="${step.dataset.invAge}"]`);
    }
    const wd = t.closest("[data-withdraw]");
    if (wd) {
      const i = U.invites.find((x) => x.id === wd.dataset.withdraw);
      if (!i || !canManageInvite(i)) return;
      return A.askFirst({
        title: i.for ? `Withdraw the invitation for ${esc(i.for)}?` : `Withdraw invitation #${i.number}?`,
        confirm: "Withdraw it",
        body: `<p>Its link stops working at once. If ${i.for ? esc(i.for) : "they"} still want${i.for ? "s" : ""} to join, make another.</p>`,
        onConfirm: () => {
          delete i.recipient;
          i.state = "withdrawn";
          i.withdrawn = "2026-11-24T10:00";
          U.flash = "Withdrawn. Its link no longer works.";
          rerender("h1");
        },
      });
    }
    const dis = t.closest("[data-disable]");
    if (dis) {
      const a = accountOf(dis.dataset.disable),
        m = mainOf(a);
      return A.askFirst({
        title: `Disable ${esc(m.name)}?`,
        danger: false,
        confirm: "Disable the account",
        body: `<p>${esc(m.name)} is signed out everywhere at once${a.seen === "now" ? ", and what they're watching stops" : ""}: browsers, apps and app passwords. They can't sign in until you enable the account.</p><p>Nothing is removed: profiles, progress and lists stay as they are.</p>`,
        onConfirm: () => {
          a.disabled = "2026-11-24";
          U.flash = `${esc(m.name)} is disabled and signed out everywhere.`;
          rerender("h1");
        },
      });
    }
    const en = t.closest("[data-enable]");
    if (en) {
      const a = accountOf(en.dataset.enable);
      delete a.disabled;
      U.flash = `${esc(mainOf(a).name)} can sign in again.`;
      return rerender("h1");
    }
    const del = t.closest("[data-delete-acct]");
    if (del) {
      const a = accountOf(del.dataset.deleteAcct),
        m = mainOf(a),
        ps = a.profiles.map((id) => profiles[id]);
      return A.askFirst({
        title: `Delete ${esc(possessive(m.name))} account (${esc(a.sign)})?`,
        confirm: `Delete ${esc(a.sign)}${ps.length > 1 ? ` and ${ps.length} profiles` : ""}`,
        body: `<p>These go, for good:</p><ul class="goes"><li>${ps.length === 1 ? `${esc(m.name)}, the profile` : `${ps.length} profiles: ${ps.map((p) => esc(p.name)).join(", ")}`}</li><li>Their progress, ratings, My List, history and playlists</li><li>Every browser, app and app password signed in to it</li></ul><p>Requests they made stay, without their name. Nothing in your libraries is touched.</p><p>${esc(m.name)} can download their data from Account before you do this. This can't be undone.</p>`,
        onConfirm: () => {
          accounts.splice(accounts.indexOf(a), 1);
          U.flash = `Deleted ${esc(a.sign)}.`;
          location.hash = "#settings/users";
        },
      });
    }
    const delP = t.closest("[data-delete-prof]");
    if (delP) {
      const p = profiles[delP.dataset.deleteProf],
        a = accountOf(p.account);
      return A.askFirst({
        title: `Delete ${esc(p.name)}?`,
        confirm: `Delete ${esc(p.name)}`,
        body: `<p>${esc(possessive(p.name))} progress, ratings, My List, history and playlists go, for good, with the apps signed in as ${esc(p.name)}. ${esc(possessive(mainOf(a).name))} account and its other profiles stay.</p><p>This can't be undone.</p>`,
        onConfirm: () => {
          a.profiles = a.profiles.filter((x) => x !== delP.dataset.deleteProf);
          U.flash = `Deleted ${esc(p.name)}.`;
          location.hash = "#settings/users/a/" + a.id;
        },
      });
    }
    const pin = t.closest("[data-clear-pin]");
    if (pin) {
      const p = profiles[pin.dataset.clearPin];
      return A.askFirst({
        title: `Remove ${esc(possessive(p.name))} PIN?`,
        danger: false,
        confirm: "Remove the PIN",
        body: `<p>Anyone signed in to the account can then switch to ${esc(p.name)} without it. ${esc(p.name)}${p.main ? "" : ` or ${esc(mainOf(accountOf(p.account)).name)}`} can set a new one in Account.</p>`,
        onConfirm: () => {
          window.boshHousehold.pinRemoved(p);
          U.flash = `${esc(possessive(p.name))} PIN is removed.`;
          rerender("h1");
        },
      });
    }
    const reset = t.closest("[data-reset-pw]");
    if (reset && reset.getAttribute("aria-disabled") !== "true") {
      const a = accountOf(reset.dataset.resetPw),
        m = mainOf(a),
        first = !SO().hasPassword(a);
      // An account with none gets its first: nothing was lost, so nobody is signed out.
      A.openDialog(
        first
          ? `<h2 id="adm-dialog-title">A password for ${esc(m.name)}</h2><div class="dialog-lede"><p>${esc(m.name)} signs in with it${SO().through(a) ? ` as well as ${esc(SO().SO.name)}` : ""}, and chooses their own when they first use it.</p></div>
        <form id="reset-form" class="dialog-form" novalidate><div class="field"><label for="reset-pw">Password to give them</label><div class="control"><input id="reset-pw" type="text" class="mono" value="otter-maple-41-lantern" autocomplete="off" aria-describedby="reset-hint"></div><p class="hint" id="reset-hint">Pass it on however you like. It works once.</p></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Set it</button></div></form>`
          : `<h2 id="adm-dialog-title">A new password for ${esc(m.name)}</h2><div class="dialog-lede"><p>${esc(m.name)} is signed out everywhere, since they may have lost control of the old one, and chooses their own when they next sign in. Tool tokens are kept.</p></div>
        <form id="reset-form" class="dialog-form" novalidate><div class="field"><label for="reset-pw">Password to give them</label><div class="control"><input id="reset-pw" type="text" class="mono" value="otter-maple-41-lantern" autocomplete="off" aria-describedby="reset-hint"></div><p class="hint" id="reset-hint">Pass it on however you like. It works once.</p></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Set it, and sign them out</button></div></form>`,
        false,
      );
      A.editing({ ready: true });
      A.dialogEl().querySelector("#reset-pw").select();
      A.dialogEl().querySelector("#reset-form").onsubmit = (ev) => {
        ev.preventDefault();
        A.closeDialog();
        SO().linksOf(a.id).password = true;
        U.flash = first
          ? `${esc(m.name)} has a password, and chooses their own when they first use it.`
          : `${esc(m.name)} has a new password, and is signed out everywhere.`;
        rerender("h1");
      };
      return;
    }
    const hand = t.closest("[data-hand-over]");
    if (hand) {
      const p = profiles[hand.dataset.handOver];
      A.openDialog(
        `<h2 id="adm-dialog-title">Hand ownership to ${esc(p.name)}?</h2><div class="dialog-lede"><p>${esc(p.name)} becomes the owner: the one who makes administrators, and whose account can't be disabled. You stay an administrator. Only ${esc(p.name)} can hand it back.</p></div>
        <form id="hand-form" class="dialog-form" novalidate><div class="field"><label for="hand-pw">Your password</label><div class="control"><input id="hand-pw" type="password" autocomplete="current-password"></div></div>
        <div class="field"><label for="hand-code">Code from your authenticator app</label><input id="hand-code" class="otp mono" inputmode="numeric" autocomplete="one-time-code" maxlength="6"></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn danger-fill">Hand over ownership</button></div></form>`,
        false,
      );
      A.dialogEl().querySelector("#hand-pw").focus();
      A.dialogEl().querySelector("#hand-form").onsubmit = (ev) => {
        ev.preventDefault();
        const pw = A.dialogEl().querySelector("#hand-pw");
        if (!pw.value) {
          pw.setAttribute("aria-invalid", "true");
          pw.focus();
          A.say("Enter your password.");
          return;
        }
        A.closeDialog();
        U.flash = `${esc(p.name)} owns the server now. You're an administrator.`;
        profiles[hand.dataset.handOver].role = "owner";
        profiles.simon.role = "admin";
        U.owner = false;
        rerender("h1");
      };
      return;
    }
    const end = t.closest("[data-end-sess]");
    if (end) {
      const li = document.getElementById(end.dataset.endSess);
      const name = li.querySelector("strong").textContent;
      li.remove();
      A.say(`Signed out ${name}.`);
      return;
    }
    const all = t.closest("[data-signout-all]");
    if (all) {
      const a = accountOf(all.dataset.signoutAll),
        m = mainOf(a);
      return A.askFirst({
        title: `Sign ${esc(m.name)} out everywhere?`,
        danger: false,
        confirm: "Sign out everywhere",
        body: `<p>Every browser, app and app password signed in to ${esc(possessive(m.name))} account stops at once. ${a.id === "simon" ? "Including this browser. " : ""}Tool tokens are kept. They can sign in again.</p>`,
        onConfirm: () => {
          if (a.id === "simon") {
            location.href = "signin.html#signin";
            return;
          }
          a.seen = a.seen === "now" ? "2026-11-24T10:00" : a.seen;
          U.flash = `${esc(m.name)} is signed out everywhere.`;
          rerender("h1");
        },
      });
    }
    const from = t.closest("[data-add-profile-from]");
    if (from) {
      const sel = document.getElementById(from.dataset.addProfileFrom);
      from.dataset.addProfile = sel.value;
    }
    const add = t.closest("[data-add-profile], [data-add-profile-from]");
    if (add) {
      const a = accountOf(add.dataset.addProfile);
      A.openDialog(
        `<h2 id="adm-dialog-title">Add a profile to ${esc(possessive(mainOf(a).name))} account</h2><div class="dialog-lede"><p>A profile is someone watching on this account, with their own progress, lists and limits. They don't sign in: ${esc(mainOf(a).name)} switches to them, from “Who's watching?”. The new profile starts with ${esc(possessive(mainOf(a).name))} limits${mainOf(a).role === "member" ? ", and can only narrow them" : `: as an administrator, that's every library and rating, so narrow them on the next page`}.</p><p>For a person who signs in themselves, <a href="#settings/users/invitations/new" data-close>invite them</a> instead.</p></div>
        <form id="addp-form" class="dialog-form" novalidate><div class="field"><label for="addp-name">Name</label><input id="addp-name" autocomplete="off"></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Add, then set limits</button></div></form>`,
        false,
      );
      A.editing();
      A.dialogEl().querySelector("#addp-name").focus();
      A.dialogEl().querySelector("#addp-form").onsubmit = (ev) => {
        ev.preventDefault();
        const name = A.dialogEl().querySelector("#addp-name").value.trim();
        if (!name) {
          A.dialogEl().querySelector("#addp-name").setAttribute("aria-invalid", "true");
          return;
        }
        const id = H.freshId(name);
        // A new profile starts within its main profile's limits, but without Record (accounts.md).
        const top =
          mainOf(a).role === "member" ? { ...structuredClone(mainOf(a).limits), record: false } : H.limits({});
        profiles[id] = { name, role: "member", tone: 1 + (a.profiles.length % 4), account: a.id, limits: top };
        a.profiles.push(id);
        A.closeDialog();
        U.flash = `Added ${esc(name)}. Its limits save as you change them.`;
        location.hash = `#settings/users/a/${a.id}/${id}`;
      };
      return;
    }
    if (t.closest("[data-make-account]")) {
      A.openDialog(
        `<h2 id="adm-dialog-title">Make an account</h2><div class="dialog-lede"><p>Give them the sign-in name and temporary password. They’ll choose a new password at first sign-in. The account starts with every library and no age limit. To add someone to an account that’s already here, use <strong>+ Profile</strong> instead.</p></div>
        <form id="mk-form" class="dialog-form" novalidate><div class="row"><div class="field"><label for="mk-name">Sign-in name</label><input id="mk-name" autocomplete="off" autocapitalize="none" spellcheck="false"></div>
        <div class="field"><label for="mk-prof">Profile name</label><input id="mk-prof" autocomplete="off"></div></div>
        <div class="field"><label for="mk-email">Email address <span class="optional">(optional)</span></label><input id="mk-email" type="email" autocomplete="off" aria-describedby="mk-email-help"><p class="hint" id="mk-email-help">They can change or verify it in Account → Email.</p></div>
        <div class="field"><label for="mk-pw">Password to give them</label><input id="mk-pw" class="mono" value="cedar-pebble-73-harbor" autocomplete="off"></div>
        <div class="dialog-foot end"><button type="button" class="btn quiet" data-close>Cancel</button><button class="btn primary">Make the account</button></div></form>`,
        false,
      );
      A.editing();
      A.dialogEl().querySelector("#mk-name").focus();
      A.dialogEl().querySelector("#mk-form").onsubmit = (ev) => {
        ev.preventDefault();
        A.clearErrors(ev.target);
        const D = A.dialogEl(),
          sign = D.querySelector("#mk-name").value.trim().toLowerCase(),
          name = D.querySelector("#mk-prof").value.trim() || sign;
        if (!sign) return A.fieldError(D.querySelector("#mk-name"), "Give the account a sign-in name.");
        if (accounts.some((a) => a.sign === sign))
          return A.fieldError(D.querySelector("#mk-name"), "That sign-in name is taken.");
        const email = D.querySelector("#mk-email");
        if (!email.validity.valid) return A.fieldError(email, emailProblem);
        const id = H.freshId(sign);
        profiles[id] = { name, role: "member", tone: 2, main: true, account: id, limits: H.limits({}, true) };
        accounts.push({
          id,
          sign,
          email: { verified: "", pending: email.value, link: email.value && mail.connected() ? "sent" : "" },
          home: false,
          twoStep: false,
          seen: "2026-11-24T10:00",
          created: "2026-11-24",
          profiles: [id],
          fresh: true,
        });
        A.closeDialog();
        U.flash = `Made ${esc(sign)}. They choose a new password when they first sign in.`;
        location.hash = "#settings/users/a/" + id;
      };
    }
  });

  /* ---------- The mockup's controls ---------- */

  addMock(
    "Email invitations",
    `
    <a href="?mail=on#settings/users/invitations/new">Invite by email</a>
    <a href="?mail=on&address=home#settings/users/invitations/new">Invite on the home network</a>
    <a href="?mail=failed#settings/users/invitations/new">First send fails</a>
    <a href="?mail=unknown#settings/users/invitations/new">No answer from mail server</a>
    <a href="?mail=limited#settings/users/invitations/new">Send limit reached</a>
    <a href="invitation.html" target="_blank" rel="noopener">Sample invitation email</a>`,
  );
  const group = addMock(
    "Users (phase 1b)",
    `
    <a href="#settings/users">Accounts</a>
    <a href="#settings/users/a/simon">An account: Simon's household</a>
    <a href="#settings/users/a/simon/kids">A profile's limits: Kids (birthday, labels)</a>
    <a href="#settings/users/a/simon/robin">A profile's limits: Robin (a rating)</a>
    <a href="#settings/users/a/priya/mila">Within the main profile's limits: Mila</a>
    <a href="#settings/users/a/priya/priya/can-do">A main profile: Can do (Priya)</a>
    <a href="#settings/users/a/simon/robin/profile">A profile's limits: Profile (role, PIN, deleting)</a>
    <a href="#settings/users/a/jordan/jordan">An administrator: Jordan (hand over ownership)</a>
    <a href="#settings/users/a/marcus">A disabled account</a>
    <a href="#settings/users/invitations">Invitations</a>
    <a href="#settings/users/invitations/new">Invite someone</a>
    <a href="#settings/users/home">Home network</a>
    <a href="#settings/users/sign-in">Sign-in: two-step, passwords, passkeys, single sign-on and Tailscale</a>
    <label><input type="checkbox" id="mock-not-owner"> Signed in as an administrator, not the owner</label>
    <label><input type="checkbox" id="mock-many-accounts"${H.more ? " checked" : ""}> 30 accounts</label>`,
  );
  group.querySelector("#mock-not-owner").onchange = (e) => {
    U.owner = !e.target.checked;
    U.made = U.draft = null;
    route();
  };
  group.querySelector("#mock-many-accounts").onchange = (e) => {
    try {
      if (e.target.checked) sessionStorage.setItem("bosh-many-accounts", "1");
      else sessionStorage.removeItem("bosh-many-accounts");
    } catch {}
    location.reload();
  };
  // The invitation form's labels: the same component as a profile's, kept in the draft until it's made.
  H.labelScopes.inv = {
    get: () => (location.hash.startsWith("#settings/users/invitations/new") && !U.made ? draft() : null),
    redraw: (sel, msg) => {
      rerender(sel);
      if (msg) A.say(msg.replace(" Saved.", ""));
    },
  };
  // Leaving the page forgets the link, shown once, and the unsent form; so does switching profile.
  // Confirming it's you draws at the same address, and keeps them.
  let inviter = "";
  renderHooks.push(() => {
    if (!location.hash.startsWith("#settings/users/invitations/new") || inviter !== mock.profile.id)
      U.made = U.draft = null;
    inviter = mock.profile.id;
  });
  window.boshUsers = { U };
})();
