// TV browsers (Samsung's and LG's): a layout that fits the screen and works
// with the remote's arrows (specs/web.md → Browsers and devices). Loaded in
// the <head> of both pages, so the layout is right before the page draws.
// On: a TV's browser, or the mockup's "TV browser" switch (or ?tv in the
// address). Styles are tv.css.
// A game controller drives the same navigation in any browser, and turns the
// TV layout on: the D-pad or left stick are the arrows, A is OK, B is Back
// (see the end of this file).
(() => {
  let on = /SMART-TV|Tizen|Web0S|webOS|NetCast|HbbTV/i.test(navigator.userAgent);
  const key = "bosh-tv";
  const asked = new URLSearchParams(location.search).get("tv");
  let saved = asked === null ? null : asked === "0" ? "0" : "1";
  try {
    if (saved !== null) sessionStorage.setItem(key, saved);
    else saved = sessionStorage.getItem(key) ?? localStorage.getItem(key);
  } catch {}
  if (saved !== null) on = saved === "1";
  document.documentElement.classList.toggle("tv", on);
  window.boshTV = {
    get on() {
      return on;
    },
    set(value, remember = false) {
      const url = new URL(location.href);
      url.searchParams.delete("tv");
      try {
        if (remember) {
          localStorage.setItem(key, value ? "1" : "0");
          sessionStorage.removeItem(key);
        } else sessionStorage.setItem(key, value ? "1" : "0");
      } catch {
        url.searchParams.set("tv", value ? "1" : "0");
      }
      if (url.href === location.href) location.reload();
      else location.replace(url);
    },
  };
  document.addEventListener("DOMContentLoaded", () => {
    document.querySelector(".um-tv")?.addEventListener("click", () => window.boshTV.set(!on, true));
  });
  // Keys from a game controller, which get the remote's handling in any browser.
  const fromPad = new WeakSet();
  let padMode = false;
  let desktopArrows = false;
  const browsing = () =>
    matchMedia("(min-width: 681px)").matches &&
    !!document.querySelector(
      "main :is(.movie-shelf, .library-sections, .sheet-actions, .entry, .resume-card, .home-feature, .recent-list, .person-card)",
    );
  function leaveArrows(e) {
    if (!desktopArrows) return;
    desktopArrows = false;
    const here = document.activeElement;
    if (e.type === "pointermove" && here?.matches("a, button") && scope() === document) here.blur();
  }
  addEventListener("pointermove", leaveArrows, { passive: true });
  addEventListener("pointerdown", leaveArrows, true);

  const focusable =
    'a[href], button:not([disabled]), input:not([type=hidden]):not([disabled]), select, textarea, summary, [tabindex]:not([tabindex="-1"])';
  const reduce = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

  function shown(el) {
    const r = el.getBoundingClientRect();
    if (!r.width || !r.height) return false;
    if (el.closest('[hidden], [inert], [aria-hidden="true"]')) return false;
    return getComputedStyle(el).visibility !== "hidden";
  }
  // Where the arrows can go: the open menu or dialog, else the page (not the mockup panel).
  function scope() {
    const open = [...document.querySelectorAll("dialog[open], [popover]:popover-open")].pop();
    return open || document.querySelector("section.player:not([hidden]):not(.mini) .p-queue:not([hidden])") || document;
  }
  function candidates(from) {
    const inMock = from?.closest?.("details.mock");
    return [...scope().querySelectorAll(focusable)].filter(
      (el) => el !== from && shown(el) && (inMock ? el.closest("details.mock") : !el.closest("details.mock")),
    );
  }
  // The rail and the toolbar stay put while the page scrolls under them, so
  // Up and Down keep to the part focus is in: the rail is reached with Left,
  // the toolbar with Up from the top of the page.
  const part = (el) => (el.closest(".rail") ? "rail" : el.closest(".toolbar") ? "bar" : "page");
  function reachable(from, key, all) {
    if (key === "ArrowLeft" || key === "ArrowRight") return all;
    if (from.closest("[popover]")) return all;
    const here = part(from);
    if (here === "rail") return all.filter((el) => part(el) === "rail");
    if (here === "bar") return key === "ArrowUp" ? [] : all.filter((el) => part(el) === "page");
    const page = all.filter((el) => part(el) === "page");
    return key === "ArrowUp" ? [page, all.filter((el) => part(el) === "bar")] : page;
  }
  // The nearest target in the direction, preferring ones in line with where focus is.
  // Into the rail from the page, focus lands on where you are (the library or
  // page that's current), not on whatever happens to sit level with focus.
  // The logo is left out: Home, just below it, goes to the same place.
  function nearest(from, key) {
    const all = candidates(from).filter(
      (el) => !el.closest(".rail-head, .card-more, .feature-controls [aria-disabled=true]"),
    );
    const shelf = from.closest(".movie-shelf");
    if (shelf && (key === "ArrowRight" || key === "ArrowLeft") && from.matches(".entry, .resume-card")) {
      const cards = all.filter((el) => shelf.contains(el) && el.matches(".entry, .resume-card"));
      const adjacent = closest(from, key, cards);
      if (adjacent || key === "ArrowRight") return adjacent;
      return (
        document.querySelector(".rail [aria-current]") ||
        closest(
          from,
          key,
          all.filter((el) => part(el) === "rail"),
        )
      );
    }
    const activeTab = document.querySelector(".library-sections [aria-current]");
    if (activeTab) {
      const first = document.querySelector("main .movie-shelf :is(.resume-card, .entry):not([aria-disabled=true])");
      if (first && key === "ArrowDown" && from.closest(".library-sections")) return first;
      if (key === "ArrowUp" && shelf && shelf.contains(first)) return activeTab;
    }
    const sets = reachable(from, key, all);
    for (const set of Array.isArray(sets[0]) ? sets : [sets]) {
      let found = closest(from, key, set);
      // Into a row of tabs, focus lands on the chosen one (a show's season), not the nearest.
      const tabs = found?.closest("[role=tablist]");
      if (tabs && !from.closest("[role=tablist]")) found = tabs.querySelector("[aria-selected=true]") || found;
      if (found && key === "ArrowLeft" && part(from) !== "rail" && part(found) === "rail") {
        const here = document.querySelector(".rail [aria-current]");
        return here && shown(here) ? here : found;
      }
      // Enter at the guide's tab stop (initially on now), not whichever
      // program happens to line up with the filter above it.
      const guide = found?.closest("[data-lv-guide]");
      if (guide && key === "ArrowDown" && !guide.contains(from))
        return guide.querySelector('.lv-cell[tabindex="0"], .lv-chan-link[tabindex="0"]') || found;
      if (found) return found;
    }
    return null;
  }
  function closest(from, key, set) {
    const c = from.getBoundingClientRect();
    const cx = c.left + c.width / 2,
      cy = c.top + c.height / 2;
    // Down from a button set in a card's corner goes back to its card.
    if (key === "ArrowDown") {
      const card = set.find((el) => {
        const r = el.getBoundingClientRect();
        return r.top <= c.top && r.left <= c.left && r.right >= c.right && r.bottom >= c.bottom;
      });
      if (card) return card;
    }
    let best = null,
      bestScore = Infinity;
    for (const el of set) {
      const r = el.getBoundingClientRect();
      const rx = r.left + r.width / 2,
        ry = r.top + r.height / 2;
      // Across, a target must lie wholly past focus. Up and down, its middle
      // need only be past focus's middle, so a button set in a card's corner
      // (Remove from Continue Watching) can be reached with Up.
      let primary, offset, overlap;
      if (key === "ArrowRight") {
        if (r.left < c.right - 4) continue;
        primary = r.left - c.right;
        offset = Math.abs(ry - cy);
        overlap = Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top);
      } else if (key === "ArrowLeft") {
        if (r.right > c.left + 4) continue;
        primary = c.left - r.right;
        offset = Math.abs(ry - cy);
        overlap = Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top);
      } else if (key === "ArrowDown") {
        if (ry <= cy + 4 || r.top <= c.top + 4) continue;
        primary = r.top - c.bottom;
        offset = Math.abs(rx - cx);
        overlap = Math.min(r.right, c.right) - Math.max(r.left, c.left);
      } else {
        if (ry >= cy - 4 || r.bottom >= c.bottom - 4) continue;
        primary = c.top - r.bottom;
        offset = Math.abs(rx - cx);
        overlap = Math.min(r.right, c.right) - Math.max(r.left, c.left);
      }
      const score = Math.max(0, primary) + (overlap > 0 ? 0 : offset * 2);
      if (score < bestScore) {
        bestScore = score;
        best = el;
      }
    }
    return best;
  }
  function move(el, key) {
    el.focus({ preventScroll: true });
    const vertical = key === "ArrowUp" || key === "ArrowDown";
    el.scrollIntoView({
      block: vertical ? "center" : "nearest",
      inline: "nearest",
      behavior: reduce() ? "auto" : "smooth",
    });
  }
  // Keys a control keeps for itself. A controller's keys are made up by this
  // script, so a browser does nothing with them by itself: a radio leaves
  // with them like a button (A chooses it), and a text field's caret, a
  // select's choice and a range's value are moved here.
  function owns(el, key, pad) {
    if (!el || el === document.body) return false;
    const across = key === "ArrowLeft" || key === "ArrowRight";
    if (pad) return across && padAdjusts(el, key === "ArrowRight" ? 1 : -1);
    if (el.matches("textarea")) return true;
    // Choices in a row (radios, sliders) take Left and Right; Up and Down leave
    // them. A closed select takes none: OK opens it.
    if (el.matches("[role=slider], input[type=range], input[type=radio]")) return across;
    // A text field moves its caret, until the caret reaches the end it's moving to.
    if (el.matches("input:not([type=checkbox]):not([type=button]):not([type=submit])") && across) {
      try {
        return key === "ArrowLeft" ? el.selectionStart > 0 : el.selectionEnd < el.value.length;
      } catch {
        return true;
      }
    }
    if (el.closest("[role=tablist], [role=radiogroup]") && across) return true;
    return false;
  }
  function padAdjusts(el, step) {
    // A slider of its own (a rating's stars) takes the arrows as keys.
    if (el.matches("[role=slider]:not(input)")) {
      const before = el.getAttribute("aria-valuenow");
      el.dispatchEvent(
        new KeyboardEvent("keydown", { key: step > 0 ? "ArrowRight" : "ArrowLeft", bubbles: true, cancelable: true }),
      );
      return document.activeElement?.getAttribute?.("aria-valuenow") !== before;
    }
    if (el.matches("select")) {
      const i = el.selectedIndex + step;
      if (i < 0 || i >= el.options.length) return false;
      el.selectedIndex = i;
      el.dispatchEvent(new Event("input", { bubbles: true }));
      el.dispatchEvent(new Event("change", { bubbles: true }));
      return true;
    }
    if (el.matches("input[type=range]")) {
      if (step > 0) el.stepUp();
      else el.stepDown();
      el.dispatchEvent(new Event("input", { bubbles: true }));
      el.dispatchEvent(new Event("change", { bubbles: true }));
      return true;
    }
    if (el.matches("textarea, input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit])")) {
      let at;
      try {
        at = step > 0 ? el.selectionEnd : el.selectionStart;
      } catch {
        return false;
      }
      if (at === null || (step < 0 && at === 0) || (step > 0 && at === el.value.length)) return false;
      el.setSelectionRange(at + step, at + step);
      return true;
    }
    return false;
  }
  function openTvSelect(select) {
    const choices = Array.from(select.options).filter(
      (option) => !option.matches(":disabled, [hidden], optgroup[hidden] *, optgroup:disabled *"),
    );
    if (!choices.length) return;
    const dialog = document.createElement("dialog");
    dialog.className = "tv-select";
    const label = select.labels?.[0]?.cloneNode(true);
    label?.querySelector("select")?.remove();
    const title = select.getAttribute("aria-label") || label?.textContent?.trim();
    if (title) {
      const heading = document.createElement("h2");
      heading.textContent = title;
      dialog.append(heading);
      dialog.setAttribute("aria-label", title);
    }
    const close = () => {
      dialog.close();
      dialog.remove();
      select.focus({ preventScroll: true });
    };
    const buttons = choices.map((option) => {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = option.label;
      if (option.selected) button.setAttribute("aria-current", "true");
      button.onclick = () => {
        close();
        if (option.selected || !select.contains(option) || option.matches(":disabled")) return;
        select.selectedIndex = option.index;
        select.dispatchEvent(new Event("input", { bubbles: true }));
        select.dispatchEvent(new Event("change", { bubbles: true }));
      };
      dialog.append(button);
      return button;
    });
    dialog.oncancel = (event) => {
      event.preventDefault();
      close();
    };
    dialog.onclick = (event) => {
      if (event.target === dialog) close();
    };
    document.body.append(dialog);
    dialog.showModal();
    (buttons.find((button) => button.hasAttribute("aria-current")) ?? buttons[0])?.focus();
  }

  const backKeys = new Set(["GoBack", "BrowserBack"]);
  const arrows = ["ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"];
  document.addEventListener("keydown", (e) => {
    const pad = fromPad.has(e);
    const desktop = !on && !pad;
    if (desktop && e.key === "Tab") leaveArrows(e);
    if (desktop && (!arrows.includes(e.key) || e.shiftKey || e.isComposing || !browsing())) return;
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    const here = document.activeElement;
    if (!desktop && here instanceof HTMLSelectElement && !here.multiple && here.size <= 1) {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        if (!e.repeat) openTvSelect(here);
        return;
      }
      if (arrows.includes(e.key)) e.preventDefault();
    }
    if (here?.closest(".tv-select") && arrows.includes(e.key)) e.preventDefault();
    const back = backKeys.has(e.key) || e.keyCode === 10009 || e.keyCode === 461;
    const player = document.querySelector("section.player:not([hidden]):not(.mini)");
    if (desktop) {
      if (
        player ||
        document.querySelector("dialog[open]") ||
        here?.closest(
          "form, input, textarea, select, [contenteditable], [role=slider], [role=tablist], [role=combobox], [role=listbox], [role=radiogroup], .lv-guide, details.mock",
        )
      )
        return;
      if (!here || here === document.body || here.matches("main,h1")) {
        desktopArrows = true;
        e.preventDefault();
        focusFirst();
        return;
      }
      if (!here.matches("a[href], button, summary, [aria-current]")) return;
    }
    if (player) {
      // Back does what Escape does there: closes a panel, then leaves.
      if (back) {
        e.preventDefault();
        (here || document.body).dispatchEvent(
          new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
        );
        return;
      }
      // The player keeps its own keys (seek, volume) with nothing focused, and
      // Left and Right on the seek bar. From any of its buttons, the arrows
      // move between them, so a remote reaches subtitles and quality too.
      const across = e.key === "ArrowLeft" || e.key === "ArrowRight";
      if (!arrows.includes(e.key) || !player.contains(here) || here === player || (here.matches(".p-bar") && across))
        return;
      e.stopImmediatePropagation();
      // Moving shows the controls, as the pointer does.
      player.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
      if (owns(here, e.key, pad)) {
        if (pad) e.preventDefault();
        return;
      }
      const next = nearest(here, e.key);
      e.preventDefault();
      if (next) move(next, e.key);
      return;
    }
    if (back) {
      e.preventDefault();
      const open = [...document.querySelectorAll("[popover]:popover-open")].pop();
      const dialog = [...document.querySelectorAll("dialog[open]")].pop();
      if (open) open.hidePopover();
      // As Escape does: a dialog with changes asks before it closes.
      else if (dialog && dialog.dispatchEvent(new Event("cancel", { cancelable: true }))) dialog.close();
      else history.back();
      return;
    }
    if (!arrows.includes(e.key)) return;
    if (owns(here, e.key, pad)) {
      if (pad) e.preventDefault();
      return;
    }
    const from = here && here !== document.body && !here.matches("main") ? here : null;
    const next = from ? nearest(from, e.key) : candidates(null).find((el) => el.closest("main"));
    if (!next && !(e.key === "ArrowRight" && from?.closest(".movie-shelf"))) return;
    e.preventDefault();
    if (desktop) desktopArrows = true;
    if (next) move(next, e.key);
  });
  // A page opens with focus on its first action, so the remote has somewhere to start.
  function focusFirst() {
    const here = document.activeElement;
    if (here && here !== document.body && !here.matches("main,h1") && shown(here)) return false;
    const task = document.querySelector("[data-mv-pick-open], .mv-pin-input, #mv-comes-h");
    if (task) {
      if (task.matches("h2")) task.tabIndex = -1;
      task.focus();
      task.scrollIntoView({ block: "nearest" });
      return true;
    }
    const first =
      document.querySelector(".home-continue .resume-card:not([aria-disabled=true])") ||
      document.querySelector(
        ".home-feature .hero-copy:not([inert]) .detail-link, main .action, main .profile-choice",
      ) ||
      document.querySelector(".recent-list a, .library-head .section-links [aria-current=page]") ||
      candidates(null).find((el) => el.closest("main") && el.getAttribute("aria-disabled") !== "true");
    first?.focus({ preventScroll: true });
    if (first?.matches(".action")) {
      // A wrapped title can push Play below the bottom of the TV.
      const reveal = () => {
        if (document.activeElement !== first) return;
        const row = first.closest(".sheet-actions") || first;
        row.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
      };
      reveal();
      document.fonts.ready.then(reveal);
    }
    return true;
  }
  const start = () => {
    if (on || padMode || desktopArrows)
      setTimeout(() => {
        if (on || padMode || (desktopArrows && browsing())) focusFirst();
        else desktopArrows = false;
      }, 60);
  };
  addEventListener("hashchange", start);
  addEventListener("load", start);

  /* ---------- Game controllers ---------- */
  // The standard layout: the D-pad is buttons 12 to 15, A is 0, B is 1,
  // Y 3, the shoulders 4 and 5, the triggers 6 and 7, Start 9; the left
  // stick is axes 0 and 1.
  const buttons = [
    [12, "ArrowUp"],
    [13, "ArrowDown"],
    [14, "ArrowLeft"],
    [15, "ArrowRight"],
    [0, "A"],
    [1, "B"],
    [3, "Y"],
    [4, "LB"],
    [5, "RB"],
    [6, "LT"],
    [7, "RT"],
    [9, "Start"],
  ];
  const held = new Map();
  let polling = false;
  function send(key) {
    const ev = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
    fromPad.add(ev);
    (document.activeElement || document.body).dispatchEvent(ev);
  }
  const playerOpen = () => document.querySelector("section.player:not([hidden]):not(.mini)");
  // A is OK: it presses what has focus, or plays and pauses in the player.
  function confirm() {
    const here = document.activeElement;
    const nowhere = !here || here === document.body || here.matches("main");
    if (playerOpen() && (nowhere || here.matches("section.player, .p-bar") || !here.closest("section.player"))) {
      send("k");
      return;
    }
    if (nowhere) {
      focusFirst();
      return;
    }
    if (here.matches("select")) return send("Enter");
    if (here.matches("input[type=range]")) return;
    if (here.matches("textarea")) return;
    // A field's own Enter first, then its form, as a keyboard's Enter would.
    if (
      here.matches(
        "input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit]):not([type=file])",
      )
    ) {
      const enter = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
      fromPad.add(enter);
      if (here.dispatchEvent(enter)) here.form?.requestSubmit();
      return;
    }
    here.click();
  }
  function act(name) {
    // The first press only brings focus into view, so nothing happens unseen.
    if (!padMode) {
      padMode = true;
      document.documentElement.classList.add("pad");
      if (focusFirst() && name !== "B") return;
    }
    if (name.startsWith("Arrow")) send(name);
    else if (name === "A") confirm();
    else if (name === "B") send("GoBack");
    else if (name === "Start") {
      // Start shows the player's controls, with focus on Play if it was nowhere.
      const player = playerOpen();
      if (!player) return;
      player.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
      const here = document.activeElement;
      if (!here || here === document.body || here === player) player.querySelector(".p-play")?.focus();
    } else if (playerOpen()) {
      // The live player's triggers change channel.
      const live = playerOpen().classList.contains("lv-player");
      const key = (
        live ? { LB: "j", RB: "l", LT: "ChannelDown", RT: "ChannelUp" } : { LB: "j", RB: "l", LT: "N", RT: "n", Y: "s" }
      )[name];
      if (key) send(key);
    }
  }
  function poll(time) {
    const pads = [...(navigator.getGamepads?.() || [])].filter(Boolean);
    if (!pads.length) {
      polling = false;
      held.clear();
      return;
    }
    const now = new Set();
    for (const pad of pads) {
      for (const [i, name] of buttons) if (pad.buttons[i]?.pressed) now.add(name);
      const [x = 0, y = 0] = pad.axes;
      if (x < -0.5) now.add("ArrowLeft");
      if (x > 0.5) now.add("ArrowRight");
      if (y < -0.5) now.add("ArrowUp");
      if (y > 0.5) now.add("ArrowDown");
    }
    // A held direction repeats after a pause, like a held key.
    for (const name of now) {
      const t = held.get(name);
      if (t === undefined) {
        held.set(name, time + 400);
        act(name);
      } else if (name.startsWith("Arrow") && time >= t) {
        held.set(name, time + 120);
        act(name);
      }
    }
    for (const name of [...held.keys()]) if (!now.has(name)) held.delete(name);
    requestAnimationFrame(poll);
  }
  addEventListener("gamepadconnected", () => {
    // A controller turns the TV layout on for the tab, as ?tv does, unless
    // the tab turned it off.
    const off = saved === "0";
    try {
      if (!on && !off) sessionStorage.setItem(key, "1");
    } catch {}
    if (!on && !off) {
      on = true;
      document.documentElement.classList.add("tv");
    }
    if (!polling) {
      polling = true;
      requestAnimationFrame(poll);
    }
  });
  // The mouse takes over again when it moves.
  const leavePad = (e) => {
    if (e.isTrusted && padMode) {
      padMode = false;
      document.documentElement.classList.remove("pad");
    }
  };
  addEventListener("pointermove", leavePad, { passive: true });
  addEventListener("pointerdown", leavePad, { passive: true });
})();
