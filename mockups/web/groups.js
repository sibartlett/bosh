// Cast destinations in the mockup. Saved membership, the next play and a
// running session have separate copies so editing one never edits another.
(() => {
  const here = -1;
  const members = [here, 0, 6, 2, 3, 4, 5];
  const online = (i) => i === here || !devices[i][3];
  const label = (i) => (i === here ? "This browser" : devices[i][0]);
  const screens =
    '<svg class="p-icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M8 6V3h13v11h-3M3 8h13v11H3zM7 22h5"/></svg>';
  // The mock keeps this account's groups across reloads of the tab.
  const storageKey = "bosh-mock-device-groups";
  let groups = [{ name: "Movie night", ids: [0, 6, 4] }];
  try {
    const data = JSON.parse(sessionStorage.getItem(storageKey));
    if (
      Array.isArray(data) &&
      data.every(
        (g) =>
          typeof g?.name === "string" &&
          Array.isArray(g.ids) &&
          g.ids.length >= 2 &&
          g.ids.every((i) => members.includes(i)),
      )
    )
      groups = data;
  } catch {}
  const saved = new Map(groups.map((g, index) => [devices.length + index, g]));
  function persist() {
    try {
      sessionStorage.setItem(storageKey, JSON.stringify([...saved.values()]));
    } catch {}
  }
  let next = devices.length + saved.size;
  let once = null;
  let draft = null;
  const panel = document.createElement("div");
  panel.className = "group-panel";
  // The status keeps its element while the page around it is redrawn, so a screen reader hears it change.
  panel.innerHTML =
    '<div></div><p class="group-hint" role="status" data-group-hint></p><div class="group-actions"></div>';
  const [body, status, actions] = panel.children;
  devicePicker.append(panel);

  // The household shares its groups: a profile with limits (kids.js) uses them, and can't change them.
  const limited = () => ["kids", "theo"].includes(mock.profile.id);
  const group = (i) => saved.get(i) || (once?.id === i ? once : null);
  const name = (i) => group(i)?.name;
  const count = (n) => (n === 1 ? "1 device" : `${n} devices`);
  function availability(ids) {
    const ready = ids.filter(online);
    return ids.length === ready.length ? count(ids.length) : `${ready.length} of ${ids.length} available`;
  }

  // A session keeps the name its group had when it started. A one-time choice is called by what plays.
  function sessionName(i) {
    const c = casts.get(i);
    if (!c) return name(i);
    return c.groupName || (c.members.length === 1 ? label(c.members[0]) : count(c.members.length));
  }

  function sync() {
    if (once?.started && !casts.has(once.id) && selectedDevice === once.id) selectedDevice = null;
    if (once && once.id !== selectedDevice) once = null;
  }

  function rows() {
    const options = new Map(saved);
    if (once) {
      options.delete(once.source);
      options.set(once.id, once);
    }
    if (!options.size) return "";
    const choices = [...options]
      .map(
        ([i, g]) =>
          `<div class="group-row">
        <button data-groups="choose" data-id="${i}" aria-pressed="${selectedDevice === i}">${screens}
          <span>${escapeText(g.name)}<small>${g === once ? "Just this time" + (g.source ? " · " + count(g.ids.length) : "") : availability(g.ids)}</small></span></button>
        ${limited() && (saved.has(i) || g.source) ? "" : `<button data-groups="${saved.has(i) || g.source ? "edit" : "new"}" data-id="${g.source ?? i}" aria-label="Edit ${escapeText(g.name)}">Edit</button>`}
      </div>`,
      )
      .join("");
    return `<div role="group" aria-labelledby="dp-groups">
      <p class="menu-head" id="dp-groups" aria-hidden="true">Device groups</p>${choices}
    </div><p class="menu-head">Other devices</p>`;
  }

  // A shortcut skips the selection step only when every member is available.
  function shortcuts(verb) {
    return [...saved]
      .filter(([, g]) => g.ids.every(online))
      .map(
        ([i, g]) =>
          `<button type="button" ${verb ? `data-where="${i}"` : `class="p-row" data-cast-to="${i}" aria-pressed="false"`}>
        ${screens}<span>${verb ? verb + " on " : ""}${escapeText(g.name)}<small>${count(g.ids.length)}</small></span></button>`,
      )
      .join("");
  }

  // One receiver can only be playing one title. Moving it leaves the
  // queue and the remaining receivers of the first session alone.
  function release(targets, keep) {
    for (const [key, c] of casts) {
      if (key === keep) continue;
      if (c.members) c.members = c.members.filter((i) => !targets.includes(i));
      if (c.members ? !c.members.length : targets.includes(key)) endCast(key);
    }
  }

  // This browser plays one title too: joining a session ends what plays here, and playing here leaves it.
  function take(targets, id) {
    release(targets, id);
    if (!targets.includes(here)) return;
    if (window.boshPlayingHere?.()) window.boshStopHere();
    window.liveStopHere?.();
  }
  function leaveHere() {
    if (castKey(here) === null) return;
    release([here]);
    updateDevices();
  }

  function start(i) {
    const g = group(i);
    const targets = g ? g.ids.filter(online) : [i];
    take(targets, i);
    if (!g) return;
    if (g === once) once.started = true;
    return { groupName: g === once && !g.source ? null : g.name, members: targets, muted: new Set() };
  }

  const timing = document.getElementById("mock-group-timing");
  timing.addEventListener("change", updateDevices);

  function sessionRow(i, c) {
    if (!c.members) return "";
    const state = c.paused ? "Paused" : c.members.length === 1 ? "Playing" : timing.value;
    return `<button class="cast-next" data-groups="session" data-id="${i}">
      ${screens}<span>${count(c.members.length)} · ${escapeText(state)}</span>
      <strong>Devices</strong></button>`;
  }

  function close() {
    body.replaceChildren();
    actions.replaceChildren();
    status.textContent = "";
    devicePicker.classList.remove("showing-group");
    devicePicker.setAttribute("aria-labelledby", "dp-title");
    draft = null;
  }
  devicePicker.addEventListener("beforetoggle", (e) => {
    if (e.newState === "closed" && draft) close();
  });

  function finish(focus, notice) {
    close();
    updateDevices();
    devicePicker.scrollTop = 0;
    (devicePicker.querySelector(focus) || devicePicker.querySelector("[data-groups=new]")).focus();
    if (notice) document.getElementById("work-status").textContent = notice;
  }
  function back() {
    if (draft.page === "delete" || draft.page === "name") {
      draft.page = draft.mode;
      draw(draft.mode === "edit" ? "[data-groups=delete]" : "[data-groups=name]");
    } else finish(draft.opener);
  }
  devicePicker.addEventListener("keydown", (e) => {
    if (draft && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      back();
    }
  });

  function open(mode, id, opener) {
    const g = group(id);
    const session = casts.get(id);
    const ids = mode === "session" ? session.members : g?.ids || [];
    draft = {
      mode,
      page: mode,
      id,
      opener,
      // A one-time choice is only called by its count: saving it asks for a name.
      name: mode === "new" ? "" : g?.name || "",
      ids: new Set(mode === "edit" ? ids : ids.filter(online)),
      muted: new Set(session?.muted),
    };
    draw();
  }

  function member(i) {
    const { mode, ids, muted } = draft;
    const selected = ids.has(i);
    const unavailable = !online(i);
    const disabled = unavailable && mode !== "edit";
    const playing = mode === "session" && selected;
    const sound = playing && (i === here || devices[i][2] === "Computer");
    const mute = muted.has(i) ? "Unmute" : "Mute";
    const session = casts.get(draft.id);
    const delayed =
      playing &&
      !session.paused &&
      session.members.length > 1 &&
      session.members.at(-1) === i &&
      timing.value !== "In sync";
    const status = delayed ? timing.value : unavailable ? "Offline" : i === here ? "Bosh player" : devices[i][1];
    const audio = playing && !sound ? " · Sound on TV" : "";
    return `<div class="group-member">
      <button type="button" role="checkbox" aria-checked="${selected}" data-groups="member" data-id="${i}" ${disabled ? "disabled" : ""}>
        <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="4"/><path d="m7 12 3.5 3.5 6.5-7"/></svg>
        <span>${label(i)}<small>${escapeText(status)}${audio}</small></span>
      </button>
      ${sound ? `<button data-groups="sound" data-id="${i}" aria-label="${mute} ${label(i)}">${mute}</button>` : ""}
    </div>`;
  }

  const allOffline = () => draft.page === "choose" && !saved.get(draft.id).ids.some(online);

  function draw(focus) {
    const { page, name, ids, id } = draft;
    const edit = page === "edit",
      review = page === "choose";
    const none = allOffline();
    const naming = edit || page === "name";
    const heading = {
      new: "Select multiple devices",
      edit: "Edit group",
      choose: name,
      session: "Playing devices",
      name: "Save group",
      delete: "Delete group?",
    }[page];
    const hint = {
      new: "Choose at least two to play in sync.",
      edit: "Choose at least two devices. Changes apply next time.",
      choose: none
        ? `None of its devices are available now.${limited() ? "" : " Edit the group to choose others."}`
        : "Only available devices will play. Your saved group stays the same.",
      session: "Apply changes to update devices and sound for this session only.",
      name: [...ids].map(label).join(" · "),
      delete: `Delete “${saved.get(id)?.name}” from this account? Anything playing will continue.`,
    }[page];
    const action =
      {
        session: "Apply changes",
        edit: "Save changes",
        name: "Save group",
        delete: "Delete group",
      }[page] || (ids.size ? `Use ${count(ids.size)}` : "Use devices");
    const items = review ? saved.get(id).ids : members;
    body.innerHTML = `<div class="cq-head">
      <button class="cq-back" data-groups="back" aria-label="Back">${icon("left")}</button>
      <h2 id="group-title">${escapeText(heading)}</h2>
      <button type="button" class="dp-done" popovertarget="device-picker" popovertargetaction="hide">Done</button></div>
      <p class="group-hint">${escapeText(hint)}</p>
      ${
        naming
          ? `<label class="group-name">Group name<input autocomplete="off" maxlength="40" value="${escapeText(name)}" aria-describedby="group-error"></label>
        <p id="group-error" role="alert"></p>`
          : ""
      }
      ${page === "name" || page === "delete" ? "" : `<div role="group" aria-label="Devices">${items.map(member).join("")}</div>`}
      ${edit ? '<button class="group-danger" data-groups="delete">Delete group</button>' : ""}`;
    actions.innerHTML = `${page === "new" && !limited() ? '<button data-groups="name">Save group</button>' : '<button data-groups="back">Cancel</button>'}
      ${
        none
          ? limited()
            ? ""
            : `<button class="group-primary" data-groups="edit" data-id="${id}">Edit group</button>`
          : `<button class="group-primary" data-groups="apply" ${page === "delete" ? "data-danger" : ""}>${action}</button>`
      }`;
    devicePicker.classList.add("showing-group");
    devicePicker.setAttribute("aria-labelledby", "group-title");
    validate();
    positionDevicePicker();
    if (!focus) devicePicker.scrollTop = 0;
    (panel.querySelector(focus || "input") || panel.querySelector(".cq-back")).focus({ preventScroll: !focus });
  }

  function needsReview() {
    return draft.page === "edit" && selectedDevice === draft.id && ![...draft.ids].every(online);
  }

  function duplicateName(id, value) {
    const candidate = value.trim().toLowerCase();
    for (const [key, g] of saved) {
      if (key !== id && g.name.toLowerCase() === candidate) return true;
    }
    return false;
  }

  function validate() {
    const { page, ids, name, id } = draft;
    const input = panel.querySelector("input");
    const duplicate = input && duplicateName(id, name);
    if (input) {
      panel.querySelector("#group-error").textContent = duplicate ? "That name is taken. Choose another." : "";
      input.setAttribute("aria-invalid", String(!!duplicate));
    }
    const min = page === "session" || page === "choose" ? 1 : 2;
    const prior = saved.get(id);
    const unchanged =
      page === "edit" &&
      prior.name === name.trim() &&
      prior.ids.length === ids.size &&
      prior.ids.every((i) => ids.has(i));
    const message =
      page === "session" && !ids.size
        ? "Keep one device or use Stop in Casting."
        : page === "choose" && !ids.size && !allOffline()
          ? "Choose an available device to continue."
          : page === "edit" && ids.size < 2
            ? "Select at least two devices to save."
            : needsReview()
              ? "Choose this group again before playing. Some devices are offline."
              : "";
    status.textContent = message;
    const disabled = page !== "delete" && (unchanged || ids.size < min || (input && (!name.trim() || duplicate)));
    for (const button of panel.querySelectorAll("[data-groups=apply],[data-groups=name]")) button.disabled = !!disabled;
  }

  panel.addEventListener("input", (e) => {
    draft.name = e.target.value;
    validate();
  });
  panel.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.isComposing && e.target.matches("input")) {
      e.preventDefault();
      panel.querySelector("[data-groups=apply]").click();
    }
  });

  function apply() {
    const { page, name, id, ids, muted } = draft;
    if (page === "delete") {
      saved.delete(id);
      persist();
      if (selectedDevice === id || once?.source === id) selectedDevice = null;
      return finish("[data-groups=new]", "Group deleted.");
    }
    if (page === "session") {
      take([...ids], id);
      Object.assign(casts.get(id), { members: [...ids], muted });
      return finish(`[data-groups=session][data-id="${id}"]`, `Playing on ${count(ids.size)}.`);
    }
    if (page === "name" || page === "edit") {
      const key = page === "edit" ? id : next++;
      const title = name.trim();
      saved.set(key, { name: title, ids: [...ids] });
      persist();
      if (needsReview()) selectedDevice = null;
      const temporary = once?.source === key;
      if (temporary) once.name = title;
      return finish(`[data-groups=choose][data-id="${temporary ? once.id : key}"]`, `Saved ${title}.`);
    }
    once = {
      source: page === "choose" ? id : null,
      name: page === "choose" ? name : count(ids.size),
      ids: [...ids],
      id: next++,
    };
    chooseDevice(once.id);
    finish(`[data-groups=choose][data-id="${once.id}"]`, `Play goes to ${count(ids.size)}.`);
  }

  function handle(button) {
    const action = button.dataset.groups;
    if (!action) return false;
    const id = Number(button.dataset.id);
    const opener = `[data-groups="${action}"]` + (button.dataset.id ? `[data-id="${id}"]` : "");
    if (action === "choose" && (id === selectedDevice || group(id).ids.every(online))) {
      chooseDevice(id);
      finish(selectedDevice === null ? '[data-device="here"]' : opener);
    } else if (action === "back") back();
    else if (action === "apply") apply();
    else if (action === "member" || action === "sound") {
      const set = action === "member" ? draft.ids : draft.muted;
      if (set.has(id)) set.delete(id);
      else set.add(id);
      draw(opener);
    } else if (action === "delete" || action === "name") {
      draft.page = action;
      draw();
    } else open(action, id, opener);
    return true;
  }

  window.playGroups = { name, sessionName, release, leaveHere, sync, rows, shortcuts, start, sessionRow, handle };
  updateDevices();
})();
