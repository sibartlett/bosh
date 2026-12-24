// Switching profile from the user menu, without leaving the page. Loaded
// after player.js, so a switch can stop what's playing.
// The rules are accounts.md → Switching profile: a PIN is asked only when
// switching to a profile that can see or do more, and only if it has one;
// never from the account's main profile.

(() => {
  // How much each profile can see or do, for the rule above. The real
  // server compares libraries, age limits, labels, Live TV and the role.
  const reach = { simon: 3, alex: 2, robin: 2, kids: 1, jamie: 2, sam: 2, nana: 2, theo: 1 };
  // Which profiles have a PIN (as on signin.html's "Who's watching?").
  const hasPin = { alex: true };
  // The list holds four alternatives. With more profiles than that, it shows three and a
  // fourth row for the rest, which opens "Who's watching?".
  const room = 4;
  let pinOutcome = "right";

  const panel = document.getElementById("user-panel");
  const box = panel.querySelector(".switcher");

  const lockIcon =
    '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M7.5 11V8a4.5 4.5 0 0 1 9 0v3M5.5 11h13v9.5h-13z"/></svg>';
  const eraseIcon =
    '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M9 5h11v14H9l-6-7zM12 9.5l5 5M17 9.5l-5 5"/></svg>';
  const backIcon = '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M14.5 6l-6 6 6 6"/></svg>';
  // The account's main profile is never asked: it sets and removes the others' PINs.
  const asksPin = (id) => hasPin[id] && mock.profile.id !== "simon" && reach[id] > reach[mock.profile.id];
  // The account's other profiles. Who joined by invitation (sample.js) is alone on an account.
  const others = () =>
    mock.profile.id === "joined"
      ? []
      : Object.values(sampleProfiles).filter((p) => p.id !== mock.profile.id && p.id !== "joined");

  const live = document.createElement("p");
  live.className = "sw-live";
  live.setAttribute("role", "status");
  document.body.append(live);
  const say = (text) => {
    live.textContent = "";
    setTimeout(() => {
      live.textContent = text;
    }, 60);
  };

  function list() {
    const all = others();
    if (!all.length) {
      box.innerHTML = "";
      return;
    }
    const more = all.length > room ? all.length - (room - 1) : 0;
    box.innerHTML = `<ul class="sw-list" aria-label="Switch profile">${all
      .slice(0, more ? room - 1 : room)
      .map(
        (p) => `<li><button type="button" class="sw-choice" data-switch="${p.id}">
        <span class="sw-avatar tone-${p.tone}" aria-hidden="true">${escapeText(p.name[0])}${asksPin(p.id) ? `<span class="sw-lock">${lockIcon}</span>` : ""}</span>
        <span class="sw-name"><span class="sw-sr">Switch to </span>${escapeText(p.name)}${asksPin(p.id) ? '<span class="sw-sr">, asks for a PIN</span>' : ""}</span></button></li>`,
      )
      .join("")}${
      more
        ? `<li><a class="sw-choice sw-more" href="signin.html#profiles">
        <span class="sw-avatar" aria-hidden="true">+${more}</span>
        <span class="sw-name">More<span class="sw-sr">: all ${all.length + 1} profiles</span></span></a></li>`
        : ""
    }</ul>`;
  }

  function pinView(p, error = "") {
    const wrong = !!error;
    box.innerHTML = `<form class="sw-pin" novalidate aria-labelledby="sw-pin-title">
      <button type="button" class="sw-back" data-switch-back>${backIcon}Back</button>
      <div class="sw-pin-head"><span class="sw-avatar tone-${p.tone}" aria-hidden="true">${escapeText(p.name[0])}</span><strong id="sw-pin-title">${possessive(escapeText(p.name))} PIN</strong></div>
      <input id="sw-pin" class="sw-pin-input" type="password" inputmode="numeric" maxlength="6" autocomplete="off" aria-labelledby="sw-pin-title" aria-describedby="sw-pin-note"${wrong ? ' aria-invalid="true"' : ""}>
      <p class="sw-note${wrong ? " sw-error" : ""}" id="sw-pin-note"${wrong ? ' role="alert"' : ""}>${wrong ? error : "4 to 6 digits."}</p>
      <div class="sw-keypad" role="group" aria-label="Number pad">${[1, 2, 3, 4, 5, 6, 7, 8, 9].map((n) => `<button type="button" tabindex="-1" data-pin-key="${n}">${n}</button>`).join("")}<span></span><button type="button" tabindex="-1" data-pin-key="0">0</button><button type="button" tabindex="-1" data-pin-key="erase" aria-label="Delete">${eraseIcon}</button></div>
      <button class="sw-go" data-switch-to="${p.id}">Switch to ${escapeText(p.name)}</button>
    </form>`;
    box.querySelector("#sw-pin").focus();
  }

  function switchTo(id) {
    const p = sampleProfiles[id];
    try {
      sessionStorage.setItem("bosh-profile", id);
    } catch {}
    // The mockup trims its sample catalog for a limited profile (kids.js),
    // so a switch to or from one loads the page again. The client doesn't.
    const limited = (x) => ["kids", "theo"].includes(x);
    if (limited(id) !== limited(mock.profile.id)) {
      location.reload();
      return;
    }
    switchLists(mock.profile.id, id);
    window.boshPush.switchProfile(mock.profile.id, id);
    mock.profile = p;
    mock.admin = p.admin;
    // The page takes the new profile's theme and fonts.
    window.boshTheme.use(id);
    // A switch is a new profile: its administration asks for the password again.
    mock.confirmed = false;
    // What's playing stops, its progress kept for the profile that watched.
    const close = document.querySelector('section.player:not([hidden]) [data-p="close"]');
    if (close) close.click();
    panel.hidePopover();
    // Stay on the page unless the new profile can't see it.
    if (location.hash.startsWith("#settings") && !p.admin) location.hash = "#home";
    else route();
    document.querySelector(".toolbar .profile").focus();
    say(`Switched to ${p.name}.`);
  }

  panel.addEventListener("click", (e) => {
    const choice = e.target.closest("[data-switch]");
    if (choice) {
      const id = choice.dataset.switch;
      window.boshLeaveThen(() => {
        if (!asksPin(id)) return switchTo(id);
        // The question closed the menu.
        if (!panel.matches(":popover-open")) panel.showPopover();
        pinView(sampleProfiles[id]);
      });
      return;
    }
    if (e.target.closest("[data-switch-back]")) {
      list();
      box.querySelector(".sw-choice")?.focus();
      return;
    }
    const key = e.target.closest("[data-pin-key]");
    if (key) {
      const input = box.querySelector("#sw-pin");
      input.value =
        key.dataset.pinKey === "erase" ? input.value.slice(0, -1) : (input.value + key.dataset.pinKey).slice(0, 6);
      input.focus();
    }
  });
  panel.addEventListener("input", (e) => {
    if (e.target.id === "sw-pin") e.target.value = e.target.value.replace(/\D/g, "").slice(0, 6);
  });
  panel.addEventListener("submit", (e) => {
    e.preventDefault();
    const form = e.target,
      id = form.querySelector("[data-switch-to]").dataset.switchTo;
    const v = form.querySelector("#sw-pin").value;
    if (v.length < 4) {
      pinView(sampleProfiles[id], "Enter 4 to 6 digits.");
      return;
    }
    if (pinOutcome === "wrong") {
      pinView(sampleProfiles[id], "That PIN didn't work. Try again.");
      return;
    }
    switchTo(id);
  });
  // Closing the menu drops a half-typed PIN.
  panel.addEventListener("toggle", (e) => {
    if (e.newState === "closed") list();
  });

  list();
  renderHooks.push(list);

  addMock(
    "Profiles",
    `<p>Switch from the user menu. Alex has a PIN, asked only from a profile that sees less (Kids).</p>
    <label>PIN check <select id="mock-pin-outcome"><option value="right">Accepts it</option><option value="wrong">Says it's wrong</option></select></label>`,
  ).querySelector("select").onchange = (e) => {
    pinOutcome = e.target.value;
  };
  const many = addMock(
    "Household",
    `<label><input type="checkbox" id="mock-many-profiles"${manyProfiles ? " checked" : ""}> Eight profiles (more than the menu fits)</label>`,
  ).querySelector("input");
  many.onchange = () => {
    try {
      if (many.checked) sessionStorage.setItem("bosh-many-profiles", "1");
      else sessionStorage.removeItem("bosh-many-profiles");
    } catch {}
    location.reload();
  };
})();
