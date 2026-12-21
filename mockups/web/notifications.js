// ?notices=empty|attention|read|failed, ?channels=on. Sample delivery stays in this tab.
(() => {
  const A = window.boshAdmin,
    push = window.boshPush;
  const query = new URLSearchParams(location.search),
    sample = query.get("notices");
  const bell = document.querySelector(".nt-bell"),
    panel = document.querySelector("#nt-list"),
    badge = bell.querySelector(".nt-count");
  addMock(
    "Notifications",
    `<a href="?channels=on&push=on#account/notifications">All channels and quiet hours</a>
    <a href="?channels=admins#settings/notifications">Administrators only</a>
    <a href="?channels=available#account/notifications">Set up ntfy and Discord</a>
    <a href="#notifications">Notification history</a>
    <a href="?notices=attention#home">Needs attention only</a>
    <a href="?notices=empty#home">Empty bell</a>
    <a href="?notices=read#home">All read</a>
    <a href="?notices=failed#account/notifications">Email delivery failed</a>
    <a href="#settings/connections">Add ntfy, Discord or a mail server</a>
    <a href="#show/show-slow-horses">Following a show</a>`,
  );
  const main = () => window.boshHousehold.profiles[mock.profile.id]?.main;
  const admin = () => main() && mock.admin;
  const profiles = new Map(),
    shared = new Set();
  const mode = query.get("channels");
  const demo = ["available", "on", "admins"].includes(mode);
  let ntfyOrigin = demo ? "https://ntfy.example.org" : "";
  const services = ["ntfy", "Discord"];
  const configuredServices = new Set(demo ? services : []);
  const destinations = ["Email", ...services];
  const audiences = { off: "Off", admins: "Administrators only", everyone: "Everyone" };
  const initial = mode === "admins" ? "admins" : demo ? "everyone" : "off";
  const availability = { ntfy: initial, Discord: initial, Email: sample === "failed" ? "everyone" : initial };
  if (demo || sample === "failed") window.boshMail.example();
  const ready = (name) => (name === "Email" ? window.boshMail.connected() : configuredServices.has(name));
  const allowed = (name) =>
    (name !== "Email" || main()) &&
    ready(name) &&
    (availability[name] === "everyone" || (availability[name] === "admins" && mock.admin));
  const email = window.boshEmail;
  if ((mode === "on" || sample === "failed") && main() && !query.has("email"))
    email.example(window.boshHousehold.accountOf(window.boshHousehold.profiles[mock.profile.id].account), "verified");
  const sampleTargets = new Set(mode === "on" ? services : []);
  const connected = () =>
    destinations.filter(
      (name) => allowed(name) && (name === "Email" ? !!email.verified() : current().targets.has(name)),
    );
  function testChannels() {
    const channels = ["Bosh"];
    if (push.available() && push.state() === "on") channels.push("push");
    return channels.concat(connected());
  }
  const testLabel = () => (testChannels().length === 1 ? "Test in Bosh" : "Send a test");
  function resetTest() {
    const button = document.querySelector("[data-test-all]");
    button.textContent = testLabel();
    button.nextElementSibling.textContent = "";
  }
  // The mock's timestamps are sample labels. The client groups by local date.
  const dayOf = ([, , time]) => (time === "Yesterday" ? time : time.endsWith("days ago") ? "Earlier" : "Today");
  function current() {
    const id = mock.profile.id;
    if (!profiles.has(id)) {
      const news = [];
      if (sample !== "empty" && sample !== "attention" && mock.state !== "empty") {
        if (shows.some((s) => s.id === "show-slow-horses") && !["kids", "theo", "robin"].includes(id))
          news.push([
            "3 new episodes of Slow Horses",
            "Season 5, episodes 4 to 6",
            "8 min ago",
            "#show/show-slow-horses/season-5",
            "shows/slow-horses/poster.jpg",
          ]);
        if (main())
          news.push(["New sign-in", "Firefox on Windows · London, UK", "24 min ago", "#account/sessions", "lock"]);
        if (admin())
          news.push([
            "Backup failed",
            "There’s no space left on the backup disk.",
            "1 hr ago",
            "#settings/backups",
            "alert",
            "admin",
          ]);
        news.push([
          "2 downloads are ready",
          "Open Downloads to collect them on this device.",
          "Yesterday",
          "#downloads",
          "check",
        ]);
        if (admin())
          news.push([
            "Daily summary",
            "3 files need attention and 2 invitations were used.",
            "Yesterday",
            "#settings/libraries/problems",
            "file",
            "admin",
          ]);
        news.push(["Download ready", "Open Downloads to watch on this device.", "3 days ago", "#downloads", "check"]);
      }
      profiles.set(id, {
        news,
        failedStory: sample === "failed" ? news[0] : null,
        read: new Set(news.filter((n) => sample === "read" || dayOf(n) !== "Today")),
        targets: new Set(sampleTargets),
        choices: new Map(),
        emailFailed: sample === "failed",
        quiet: false,
        from: "22:00",
        to: "07:00",
        summary: "09:00",
      });
    }
    return profiles.get(id);
  }
  // Recheck the active role even when the profile already has stories.
  const visibleNews = ({ news }) => (admin() ? news : news.filter((story) => story[5] !== "admin"));
  const phone = matchMedia("(max-width: 680px)");
  const direct = () => phone.matches || document.documentElement.classList.contains("tv");
  const historyLink = "#notifications";
  const settingsLink = `<a class="nt-settings" href="#account/notifications" aria-label="Notification settings" title="Notification settings">${A.svg("manage")}</a>`;
  const taskLimit = 3,
    storyLimit = 5;
  const markAll = (count) =>
    count ? `<button data-read>Mark all ${count > storyLimit ? count + " " : ""}as read</button>` : "";

  function attention(tasks, compact, collapsed = false) {
    if (!tasks.length) return "";
    const links = (compact ? tasks.slice(0, taskLimit) : tasks)
      .map(
        ({ kind, icon, text, sub, href }) =>
          `<a class="attn-${kind}" href="${href}">${A.svg(icon)}<span>${text}<small>${sub}</small></span></a>`,
      )
      .join("");
    if (compact)
      return `<section class="nt-attention">
      <div class="nt-head"><h2>Needs attention</h2>${tasks.length > taskLimit ? `<a href="${historyLink}" class="nt-more">All ${tasks.length} tasks</a>` : ""}</div>${links}</section>`;
    return `<details class="nt-attention"${collapsed ? "" : " open"}><summary>Needs attention <span>${tasks.length}</span></summary>${links}</details>`;
  }
  function storyLink(story, index, { read, failedStory }, group) {
    const [title, body, time, link, icon] = story;
    const isRead = read.has(story);
    return `<a href="${link}" data-news="${index}" class="nt-item${isRead ? "" : " nt-new"}">
      ${icon.includes("/") ? `<img alt="" src="${icon}">` : A.svg(icon)}
      <span><strong>${isRead ? "" : '<span class="adm-sr">Unread. </span>'}${title}</strong>
      <span>${body}</span>${group === time ? "" : `<small>${time}${icon === "lock" ? " · Review sessions" : ""}</small>`}
      ${story === failedStory ? '<span class="nt-fail">Couldn’t send by email</span>' : ""}</span></a>`;
  }
  function historyPage(page, tasks, news, n, state) {
    const unreadOnly = location.hash === "#notifications/unread";
    const groups = { Today: [], Yesterday: [], Earlier: [] };
    news.forEach((story, index) => {
      const isRead = state.read.has(story);
      if (unreadOnly && isRead) return;
      const day = dayOf(story);
      const label = isRead ? "Mark as unread" : "Mark as read";
      groups[day].push(
        `<div class="nt-story-row">${storyLink(story, index, state, day)}<button data-toggle-news="${index}" aria-label="${label}, ${story[0]}">${label}</button></div>`,
      );
    });
    const rows = Object.entries(groups)
      .map(([day, items]) =>
        items.length ? `<section class="nt-story-day"><h2>${day}</h2>${items.join("")}</section>` : "",
      )
      .join("");
    page.innerHTML = `<header class="nt-head"><h1 tabindex="-1">Notifications</h1>${settingsLink}</header>
      ${attention(tasks, false, state.collapsed ?? (tasks.length > taskLimit && news.length > 0))}
      <div class="nt-head"><nav class="section-links" aria-label="Show notifications">
      <a href="#notifications"${unreadOnly ? "" : ' aria-current="page"'}>All</a>
      <a href="#notifications/unread"${unreadOnly ? ' aria-current="page"' : ""}>Unread${n ? ` (${n})` : ""}</a></nav>
      ${markAll(n)}</div>
      ${rows || `<p class="nt-empty">${unreadOnly ? "No unread notifications." : "No notifications yet."}</p>`}`;
    const details = page.querySelector("details");
    if (details)
      details.ontoggle = () => {
        if (details.isConnected) state.collapsed = !details.open;
      };
  }
  function paint() {
    const state = current(),
      news = visibleNews(state);
    const unread = [],
      seen = [];
    news.forEach((story, i) => (state.read.has(story) ? seen : unread).push(i));
    const n = unread.length;
    badge.hidden = !n;
    badge.textContent = n;
    const tasks = admin() && sample !== "empty" ? A.attention() : [];
    bell.classList.toggle("nt-pending", tasks.length > 0);
    const label = [
      "Notifications",
      n && `${n} unread`,
      tasks.length && `${tasks.length} ${tasks.length === 1 ? "item needs" : "items need"} attention`,
    ]
      .filter(Boolean)
      .join(", ");
    bell.setAttribute("aria-label", label);
    bell.title = label;
    const page = document.querySelector(".nt-history");
    if (page) historyPage(page, tasks, news, n, state);
    if (direct()) {
      if (panel.matches(":popover-open")) panel.hidePopover();
      bell.removeAttribute("popovertarget");
      panel.replaceChildren();
      return;
    }
    bell.setAttribute("popovertarget", panel.id);
    const preview = unread
      .concat(seen)
      .slice(0, storyLimit)
      .map((i) => storyLink(news[i], i, state))
      .join("");
    panel.innerHTML = `<div class="nt-preview">${attention(tasks, true)}
      <div class="nt-head"><h2>Notifications</h2>${markAll(n)}</div>
      ${preview || "<p>No notifications yet.</p>"}</div>
      <footer class="nt-head"><a href="#notifications">View all notifications ${A.svg("right")}</a>${settingsLink}</footer>`;
  }
  function interact(e) {
    const root = e.currentTarget;
    const toggle = e.target.closest("[data-toggle-news]");
    const position = toggle ? [...root.querySelectorAll("[data-toggle-news]")].indexOf(toggle) : -1;
    if (toggle || e.target.closest("[data-read]")) {
      const state = current(),
        news = visibleNews(state),
        { read } = state;
      let message = "All notifications read.";
      if (toggle) {
        const story = news[toggle.dataset.toggleNews];
        if (read.delete(story)) message = "Marked as unread.";
        else {
          read.add(story);
          message = "Marked as read.";
        }
      } else news.forEach((story) => read.add(story));
      paint();
      const buttons = root.querySelectorAll("[data-toggle-news]");
      const next = toggle && buttons[Math.min(position, buttons.length - 1)];
      (next || root.querySelector("[data-news]") || root.querySelector(".section-links [aria-current]")).focus();
      A.say(message);
      return;
    }
    const a = e.target.closest("a");
    if (!a) return;
    if (root === panel) panel.hidePopover();
    if (a.matches(".nt-more")) {
      current().collapsed = false;
      if (location.hash === historyLink) {
        paint();
        view.querySelector(".nt-attention summary").focus();
      }
    }
    if (a.hasAttribute("data-news")) {
      const state = current();
      state.read.add(visibleNews(state)[a.dataset.news]);
      paint();
    }
  }
  function artworkError(e) {
    if (e.target.matches("img")) e.target.outerHTML = A.svg("tv");
  }
  extraPages.notifications = {
    title: () => "Notifications",
    render: () => {
      view.innerHTML = '<div class="nt-history"></div>';
      const page = view.firstElementChild;
      page.addEventListener("click", interact);
      page.addEventListener("error", artworkError, true);
    },
  };
  renderHooks.push(paint);
  phone.addEventListener("change", paint);
  bell.addEventListener("click", (e) => {
    if (!direct()) return;
    e.preventDefault();
    if (location.hash === historyLink) view.querySelector("h1").focus();
    else location.hash = historyLink;
  });
  panel.addEventListener("error", artworkError, true);
  panel.addEventListener("click", interact);
  panel.addEventListener("toggle", () => {
    if (panel.matches(":popover-open")) {
      panel.querySelector(".nt-preview").scrollTop = 0;
      panel.querySelector(".nt-attention a:not(.nt-more),[data-news],footer a").focus({ preventScroll: true });
    }
  });

  const everyday = ["New episodes of shows you follow", "Available in My List", "Downloads"];
  const required = ["Backup failures", "Low disk space"];
  const server = [
    ...required,
    "Offline locations",
    "Scan problems",
    "Moves from Plex",
    "Connection problems",
    "Playback problems",
    "New administrators",
    "Invitations used",
    "Failed sign-in attempts",
    "Updates",
  ];
  const emailed = [...required, "Connection problems", "Playback problems"];
  const enabled = (kind, ch) =>
    current().choices.get(kind + "-" + ch) ??
    (ch === "Bosh" || ch === "Push" || (ch === "Email" && emailed.includes(kind)));
  const check = (label, id, on, attrs = "") =>
    `<div class="switch-row"><label class="switch"><input type="checkbox" role="switch" id="${id}" ${attrs} ${on ? "checked" : ""}><span class="track" aria-hidden="true"></span><span class="switch-label">${label}</span></label></div>`;
  const time = (label, key) =>
    `<div class="field"><label for="nt-${key}">${label}</label><input id="nt-${key}" type="time" required data-time="${key}" value="${current()[key]}"></div>`;
  function kinds(title, items) {
    // Keep channel order stable when a destination is replaced.
    const channels = ["Bosh", "Push", ...connected()];
    return `<section class="pb-section" data-kinds="${title}"><div class="pb-head"><h2>${title}</h2></div>
    ${items === server ? '<p class="area-sub" id="nt-required">Backup failures and low disk space always appear in Bosh. After two days, they also reach you during quiet hours.</p>' : '<p class="area-sub">Push choices apply to every device where you allow notifications.</p>'}
    <table class="nt-table"><thead><tr><td></td>${channels.map((c) => `<th scope="col">${c}</th>`).join("")}</tr></thead>
    <tbody>${items
      .map(
        (k) =>
          `<tr><th scope="row">${k}</th>${channels
            .map((c) => {
              const fixed = required.includes(k) && c === "Bosh";
              return `<td><label><input type="checkbox" aria-label="${k}, ${c}" data-kind="${k}" data-channel="${c}" ${enabled(k, c) ? "checked" : ""} ${fixed ? 'disabled aria-describedby="nt-required"' : ""}><span>${c}</span></label></td>`;
            })
            .join("")}</tr>`,
      )
      .join("")}</tbody></table></section>`;
  }
  const fields = {
    ntfy: [
      ["Topic", true],
      ["Access token (optional)", false],
    ],
    Discord: [["Webhook address", true]],
  };
  function emailDelivery() {
    if (!allowed("Email")) return "";
    const value = email.verified();
    const failed = current().emailFailed && value;
    return `<details class="nt-target" id="nt-account-email"><summary>Email<small class="${failed ? "nt-fail" : ""}">${failed ? "Delivery failed" : value ? "Verified" : "Set up"}</small></summary>
      <div class="nt-saved" data-saved="Email">
      <p class="area-sub">${value ? escapeText(value) : "Verify your account email to receive notifications."}</p>
      <div class="row-actions">${value ? '<button class="btn secondary" data-retest>Test</button>' : ""}<a class="btn quiet" href="#account/email">Manage email</a></div>
      <p class="hint" role="status"></p></div></details>`;
  }
  function form(name, group = false, edit = false) {
    const configured = (group ? shared : current().targets).has(name);
    if (!group && !allowed(name)) {
      if (!configured) return "";
      return `<details class="nt-target"><summary>${name}<small>Paused</small></summary><div class="nt-saved" data-saved="${name}"><p class="area-sub">${availability[name] === "admins" && !mock.admin ? "Only administrators can use this service." : "This service is unavailable."}</p><button class="btn quiet" data-remove-target>Disconnect</button></div></details>`;
    }
    return `<details class="nt-target"><summary>${group ? (name === "ntfy" ? "Topic for administrators" : "Channel for administrators") : name}<small>${configured ? "Connected" : "Set up"}</small></summary>
    ${
      configured && !edit
        ? `<div class="nt-saved" data-saved="${name}" ${group ? "data-group" : ""}>
      <p class="area-sub">${{ ntfy: "Saved topic", Discord: "Saved webhook" }[name]} · ••••••</p>
      <div class="row-actions"><button class="btn secondary" data-retest>Test</button>
      <button class="btn quiet" data-replace>Replace…</button><button class="btn quiet" data-remove-target>Disconnect</button></div><p class="hint" role="status"></p></div>`
        : `<form data-target="${name}" ${group ? "data-group" : ""} autocomplete="off">
    ${name === "ntfy" ? `<p class="hint">Posts to ${escapeText(ntfyOrigin)}. Anyone who can read the topic can see these notifications.</p>` : '<p class="hint">Everyone in the Discord channel can read these notifications.</p>'}
    ${fields[name].map(([label, required], i) => `<div class="field"><label for="nt-${name}-${i}">${label}</label><input id="nt-${name}-${i}" type="password" ${required ? "required" : ""} autocomplete="new-password"></div>`).join("")}
    <div class="row-actions"><button class="btn primary">Save</button>
    <button class="btn secondary" value="test">Test</button>
    ${configured ? '<button type="button" class="btn quiet" data-replace>Cancel</button>' : ""}</div>
    <p class="hint" role="status"></p></form>`
    }</details>`;
  }
  function account() {
    const s = current(),
      state = push.state();
    return `<div class="nt-prefs"><section class="pb-section"><div class="pb-head"><h2>Delivery</h2></div>
    ${check("Push notifications on this device", "nt-push", push.available() && state === "on", 'aria-describedby="nt-reason"' + (!push.available() || state === "blocked" ? " disabled" : ""))}
    <p class="hint" id="nt-reason">${!push.available() ? "Push is unavailable on this device." : state === "blocked" ? "Allow notifications in your browser’s settings." : state === "refused" ? push.reason() : ""}</p>
    ${emailDelivery()}${services.map((n) => form(n)).join("")}
    <button type="button" class="btn secondary" data-test-all>${testLabel()}</button><p class="hint" role="status"></p></section>
    ${kinds("Your library", everyday)}
    ${main() ? `<section class="pb-section"><div class="pb-head"><h2>Account security</h2></div><p class="area-sub">Sign-in and security alerts always appear in Bosh, even during quiet hours. ${allowed("Email") ? "Only push and verified email can also receive them." : "Only push can also receive them."}</p><a href="#account/sessions">Review sessions</a></section>` : ""}
    <section class="pb-section"><div class="pb-head"><h2>Timing</h2></div>
    ${check("Quiet hours", "nt-quiet", s.quiet)}
    <div id="nt-hours" ${s.quiet ? "" : "hidden"}><div class="nt-times">${time("From", "from")}${time("Until", "to")}</div>
    <p class="hint">Times are local to you. Bosh keeps adding to the list and sends the rest together afterward.</p></div>
    ${admin() ? time("Daily summary", "summary") + '<p class="hint">Scan problems and invitations used, only on days with news.</p>' : ""}</section>${admin() ? kinds("Server", server) : ""}</div>`;
  }
  window.boshNotifications = {
    paint,
    account,
    connections,
    listArea,
    downloads: () => enabled("Downloads", "Push"),
    setDownloads: (on) => current().choices.set("Downloads-Push", on),
    episodes: () => ["Bosh", "Push", ...connected()].some((c) => enabled(everyday[0], c)),
  };
  // Like Automation, first setup starts at Connections. The sidebar follows
  // the current route so Cancel and Back leave no empty area behind.
  const home = "#settings/notifications";
  const hub = "#settings/connections";
  const mail = hub + "/smtp";
  window.boshMail.links.push(`<a class="btn secondary" id="nt-return" href="${home}">Notification settings</a>`);
  const hasService = () => configuredServices.size > 0 || window.boshMail.connected() || availability.Email !== "off";
  const adding = (parts) =>
    parts[1] === "notifications" &&
    parts[2] === "new" &&
    services.find((n) => n.toLowerCase() === parts[3] && !ready(n));
  function listArea(parts) {
    A.addArea(
      ["notifications", "Notifications", "Choose who can use each service."],
      "Upkeep",
      hasService() || !!adding(parts),
    );
  }
  function addLink(name, fromSettings = false) {
    return `<a class="btn secondary" href="${home}/new/${name.toLowerCase()}${fromSettings ? "/more" : ""}">${A.svg("plus")}Add ${name}</a>`;
  }
  function connections() {
    const added = services.filter(ready);
    const missing = services.find((n) => !ready(n));
    return `<section class="pb-section" aria-labelledby="nt-hub">
      <div class="pb-head"><h2 id="nt-hub">Notifications</h2></div>
      ${added.length ? `<p class="area-sub">Manage ${added.join(" and ")}${missing ? " or add " + missing : ""} in <a href="${home}">Notifications</a>.</p>` : '<p class="area-sub">Send updates to a topic or a Discord channel.</p>'}
      ${!added.length ? `<div class="row-actions">${services.map((n) => addLink(n)).join("")}</div>` : ""}
      ${ready("Email") ? `<p class="area-sub"><a data-email-settings href="${home}">Email notifications</a></p>` : ""}
    </section>`;
  }
  function addressForm(isNew) {
    return `<form id="nt-origin" novalidate>
      <div class="field"><label for="nt-address">ntfy server address</label>
        <input type="url" id="nt-address" required value="${escapeText(ntfyOrigin)}" placeholder="https://ntfy.example.org" aria-describedby="nt-address-help nt-address-error">
        <p class="hint" id="nt-address-help">All topics use this server.</p>
        <p class="field-error" id="nt-address-error" role="alert" hidden></p>
      </div>
      <div class="row-actions">${isNew ? addActions("ntfy") : '<button class="btn secondary">Save address</button>'}</div></form>`;
  }
  const fromNotifications = () => location.hash.endsWith("/more") && hasService();
  function addActions(name) {
    return `<button class="btn primary" ${name === "Discord" ? 'type="button" data-add-discord' : ""}>Add ${name}</button><a href="${fromNotifications() ? home : hub}" class="btn quiet">Cancel</a>`;
  }
  function audience(name, isNew = false) {
    const options = Object.entries(audiences)
      .map(([id, text]) => `<option value="${id}"${availability[name] === id ? " selected" : ""}>${text}</option>`)
      .join("");
    return `<div class="field"><label id="nt-label-${name}" for="nt-${name}">Available to</label>
      <div class="control"><select id="nt-${name}" ${isNew ? "" : `data-audience="${name}"`} aria-labelledby="nt-title-${name} nt-label-${name}">${options}</select>${A.svg("down", "chev")}</div></div>`;
  }
  function emailSetup() {
    if (ready("Email"))
      return `<p class="area-sub">Turning off notifications keeps the mail server connected. <a href="${mail}">Manage mail server</a></p>`;
    return availability.Email === "off"
      ? ""
      : `<p class="area-sub"><a href="${mail}/notifications">Set up email</a> to start sending notifications.</p>`;
  }
  function service(name) {
    const on = availability[name] !== "off";
    return `<section class="pb-section" data-service="${name}">
      <div class="pb-head"><h2 id="nt-title-${name}">${name === "Email" ? "Email notifications" : name}</h2></div>
      ${audience(name)}
      ${name === "ntfy" ? addressForm(false) : ""}
      ${name === "Email" ? emailSetup() : on ? form(name, true) : ""}
    </section>`;
  }
  function addPage(name) {
    return (
      A.areaHead("notifications", {
        title: "Add " + name,
        back: fromNotifications() ? [home, "Notifications"] : [hub, "Connections"],
      }) +
      `<div class="nt-prefs"><section class="pb-section"><h2 class="adm-sr" id="nt-title-${name}">${name}</h2>
      <p class="area-sub">${name === "ntfy" ? "Choose who can use this server for their own topics." : "Choose who can add a Discord webhook in Account."}</p>
      ${audience(name, true)}
      ${name === "ntfy" ? addressForm(true) : `<div class="row-actions">${addActions(name)}</div>`}</section></div>`
    );
  }
  function focusService(name) {
    addEventListener(
      "hashchange",
      () => {
        if (location.hash !== home) return;
        const field = document.getElementById("nt-" + name);
        field?.focus({ preventScroll: true });
        field?.scrollIntoView({ block: "center" });
      },
      { once: true },
    );
  }
  function addService(name) {
    configuredServices.add(name);
    availability[name] = document.getElementById("nt-" + name).value;
    focusService(name);
    location.hash = home;
  }
  function redrawService(name) {
    document.querySelector(`[data-service="${name}"]`).outerHTML = service(name);
    document.getElementById("nt-" + name).focus();
    A.say("Saved.");
  }
  window.boshAreas.notifications = {
    title: (parts) => {
      const name = adding(parts);
      return name ? "Add " + name : "Notifications";
    },
    page(parts) {
      const name = adding(parts);
      if (name) return addPage(name);
      const head = A.areaHead("notifications", { title: "Notifications" });
      if (!hasService())
        return head + `<p class="area-sub">Add a service in <a href="${hub}">Connections</a> first.</p>`;
      const remaining = services.filter((n) => !ready(n));
      return (
        head +
        `<div class="nt-prefs"><p class="area-sub">Choose who can set up personal notifications in Account.</p>
        ${services.filter(ready).map(service).join("")}${service("Email")}
        ${remaining.length ? `<div class="row-actions">${remaining.map((n) => addLink(n, true)).join("")}</div>` : ""}</div>`
      );
    },
  };

  document.addEventListener("change", (e) => {
    const t = e.target;
    if (!t.closest(".nt-prefs")) return;
    if (t.dataset.audience) {
      const name = t.dataset.audience;
      const wasOff = availability[name] === "off";
      availability[name] = t.value;
      if (wasOff || t.value === "off") redrawService(name);
      else A.say("Saved.");
      return;
    }
    if (t.id === "nt-push") {
      if (push.available()) push.set(t.checked);
      resetTest();
      t.checked = push.state() === "on";
      if (push.state() === "refused") document.querySelector("#nt-reason").textContent = push.reason();
      return;
    }
    if (t.id === "nt-quiet") {
      current().quiet = t.checked;
      document.querySelector("#nt-hours").hidden = !t.checked;
    } else if (t.dataset.time) {
      const s = current();
      if (!t.value) t.value = s[t.dataset.time];
      s[t.dataset.time] = t.value;
    } else if (t.dataset.kind) current().choices.set(t.dataset.kind + "-" + t.dataset.channel, t.checked);
    else return;
    A.say("Saved.");
  });
  function refresh(el, edit) {
    const box = el.closest(".nt-target"),
      name = el.dataset.target || el.dataset.saved;
    const host = document.createElement("div");
    host.innerHTML = form(name, el.hasAttribute("data-group"), edit);
    const next = host.firstElementChild;
    box.replaceWith(next);
    next.open = edit;
    next.querySelector(edit ? "input" : "summary").focus();
  }
  function finish(el, remove = false) {
    const name = el.dataset.target || el.dataset.saved,
      group = el.hasAttribute("data-group");
    const targets = group ? shared : current().targets;
    if (remove) targets.delete(name);
    else targets.add(name);
    if (!group && !allowed(name)) {
      el.closest(".nt-target").remove();
      document.querySelector("[data-test-all]").focus();
    } else refresh(el, false);
    if (!group) {
      resetTest();
      document.querySelector('[data-kinds="Your library"]').outerHTML = kinds("Your library", everyday);
      if (admin()) document.querySelector('[data-kinds="Server"]').outerHTML = kinds("Server", server);
    }
    A.say(remove ? "Disconnected." : "Connected.");
  }
  // Simulate the profile and server test budgets in this tab.
  let tests = [];
  function canTest(status) {
    const now = Date.now(),
      id = mock.profile.id;
    tests = tests.filter((test) => now - test.at < 600000);
    if (tests.length >= 30 || tests.filter((test) => test.id === id).length >= 5) {
      status.textContent = "Too many tests. Try again in 10 minutes.";
      return false;
    }
    tests.push({ id, at: now });
    return true;
  }
  document.addEventListener("click", (e) => {
    const t = e.target;
    if (
      t.closest("#nt-return,[data-email-settings]") ||
      (location.hash === mail + "/notifications" && t.closest(`a[href="${home}"]`))
    )
      focusService("Email");
    if (t.matches("[data-add-discord]")) addService("Discord");
    if (t.matches("[data-test-all]")) {
      const status = t.nextElementSibling;
      if (!canTest(status)) return;
      const news = current().news;
      news.unshift([
        "Test notification",
        "Sent from Notification settings.",
        "Just now",
        "#account/notifications",
        "check",
      ]);
      paint();
      status.textContent =
        current().emailFailed && connected().includes("Email")
          ? "Couldn’t send by email. Check your address."
          : "Test sent to " + testChannels().join(", ") + ".";
    }
    if (t.matches("[data-retest]")) {
      const saved = t.closest(".nt-saved");
      const status = saved.querySelector('[role="status"]');
      if (!canTest(status)) return;
      status.textContent =
        saved.dataset.saved === "Email" && current().emailFailed
          ? "Couldn’t send. Check the destination."
          : "Test sent.";
    }
    if (t.matches("[data-replace]")) refresh(t.closest("form,.nt-saved"), !t.form);
    if (t.matches("[data-remove-target]")) {
      const el = t.closest(".nt-saved");
      A.askFirst({
        title: "Disconnect " + el.dataset.saved + "?",
        body: "<p>Notifications will no longer go to this destination.</p>",
        confirm: "Disconnect",
        onConfirm: () => finish(el, true),
      });
    }
  });
  function saveOrigin(f) {
    const status = f.querySelector("#nt-address-error");
    const input = f.querySelector("input");
    const value = input.value.trim();
    let url;
    try {
      url = new URL(value);
    } catch {
      // The same field explains invalid URLs and unsupported origins.
    }
    if (
      !url ||
      url.protocol !== "https:" ||
      url.username ||
      url.password ||
      url.pathname !== "/" ||
      !/^https:\/\/[^/?#@\\\s]+\/?$/i.test(value)
    ) {
      input.setAttribute("aria-invalid", "true");
      status.hidden = false;
      input.focus();
      status.textContent = "Use an HTTPS server address without a topic or sign-in details.";
      return;
    }
    status.hidden = true;
    input.removeAttribute("aria-invalid");
    const save = () => {
      if (ntfyOrigin && ntfyOrigin !== url.origin) {
        sampleTargets.delete("ntfy");
        shared.delete("ntfy");
        profiles.forEach((profile) => profile.targets.delete("ntfy"));
      }
      ntfyOrigin = url.origin;
      if (!ready("ntfy")) addService("ntfy");
      else redrawService("ntfy");
    };
    if (ntfyOrigin && ntfyOrigin !== url.origin)
      A.askFirst({
        title: "Change the ntfy server?",
        body: "<p>Everyone will need to reconnect their topic. Bosh will remove all saved ntfy topics and tokens.</p>",
        confirm: "Change server",
        onConfirm: save,
      });
    else save();
  }
  // Mockup only. NT5 enforces these rules on the server before any request.
  function validTarget(f, status) {
    const value = f.querySelector("input").value;
    if (
      f.dataset.target === "Discord" &&
      !/^https:\/\/discord\.com\/api\/(?:v[0-9]+\/)?webhooks\/[0-9]+\/[A-Za-z0-9_-]+$/.test(value)
    ) {
      status.textContent = "Use the webhook URL copied from Discord’s channel settings.";
      return false;
    }
    if (f.dataset.target === "ntfy" && !/^[a-zA-Z0-9_-]{1,64}$/.test(value)) {
      status.textContent = "Use a topic of up to 64 letters, numbers, hyphens or underscores.";
      return false;
    }
    return true;
  }
  document.addEventListener("submit", (e) => {
    const f = e.target;
    if (f.id === "nt-origin") {
      e.preventDefault();
      saveOrigin(f);
      return;
    }
    if (!f.matches("form[data-target]")) return;
    e.preventDefault();
    const status = f.querySelector('[role="status"]');
    if (!validTarget(f, status)) return;
    if (e.submitter?.value === "test") {
      if (!canTest(status)) return;
      status.textContent =
        sample === "failed" ? "Couldn’t connect. Check the address and sign-in details." : "Test sent.";
    } else finish(f);
  });
})();
