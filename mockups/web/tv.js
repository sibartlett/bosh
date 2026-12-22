// TV browsers (Samsung's and LG's): a layout that fits the screen and works
// with the remote's arrows (specs/web.md → Browsers and devices). Loaded in
// the <head> of both pages, so the layout is right before the page draws.
// On: a TV's browser, or the mockup's "TV browser" switch (or ?tv in the
// address). Styles are tv.css.
// The first controller input enables TV mode unless disabled.
// Controller navigation: the D-pad or left stick are the arrows, A is OK, B is Back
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
    get directional() {
      return on || padMode || desktopArrows;
    },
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
  // Keep the TV sidebar expanded between mouse down and click in WebKit.
  document.addEventListener("mousedown", (event) => {
    if (on && event.button === 0 && event.target.closest("#destinations a, .settings-link")) event.preventDefault();
  });
  document.addEventListener("click", (event) => {
    if (on) event.target.closest("#destinations a, .settings-link")?.focus({ preventScroll: true });
  });
  // Keys from a game controller, which get the remote's handling in any browser.
  const fromPad = new WeakSet();
  let padMode = false;
  let desktopArrows = false;
  const browsing = () =>
    matchMedia("(min-width: 681px)").matches &&
    !!document.querySelector(
      "main.library, main :is(.dl-page, .search-browse, [data-edit-search], .movie-shelf, .library-sections, .sheet-actions, .entry, .resume-card, .home-feature, .recent-list, .person-card)",
    );
  let desktopStop = null;

  // Only an arrow that actually moved focus into a field can hand it back.
  // Typing can change the search route while the same input stays focused.
  let arrowField = null;
  function rememberField(previous) {
    const field = document.activeElement;
    if (!(field instanceof HTMLInputElement) || field === previous || field.selectionStart === null) return;
    arrowField = field;
    field.addEventListener(
      "blur",
      () => {
        arrowField = null;
      },
      { once: true },
    );
  }

  function fieldExit(here) {
    return (
      here instanceof HTMLInputElement &&
      here === arrowField &&
      here.selectionStart !== null &&
      here.selectionStart === here.selectionEnd &&
      !here.list &&
      !here.closest('[aria-expanded="true"], [role=combobox]')
    );
  }

  let pointerX, pointerY;
  function leaveArrows(e) {
    if (e) {
      // WebKit fires pointermove as rows scroll beneath a stationary mouse.
      if (!e.isTrusted || (e.type === "pointermove" && e.clientX === pointerX && e.clientY === pointerY)) return;
      pointerX = e.clientX;
      pointerY = e.clientY;
    } else desktopStop = null;
    if (e?.type !== "pointermove") arrowField = null;
    if (!desktopArrows && !padMode) return;
    if (e && padMode) {
      padMode = false;
      document.documentElement.classList.remove("pad");
    }
    desktopArrows = false;
    railReturn = null;
    if (on) return;
    // Tab keeps native focus. A pointer hides the arrow ring without losing
    // the starting point for the next arrow. Leave fields and dialogs alone.
    const here = document.activeElement;
    if (
      e &&
      here instanceof HTMLElement &&
      here.matches("a, button, summary") &&
      !here.closest(".player, form") &&
      scope() === document
    ) {
      desktopStop = here;
      here.blur();
    }
  }

  function resumeArrows() {
    const stop = desktopStop;
    desktopStop = null;
    const top = document.querySelector(".toolbar")?.getBoundingClientRect().bottom ?? 0;
    if (stop?.isConnected && stop.matches(focusable) && shown(stop)) {
      const box = stop.getBoundingClientRect();
      const row = stop.closest(".poster-row")?.getBoundingClientRect();
      if (
        box.bottom > (stop.closest("main") ? top : 0) &&
        box.top < window.innerHeight &&
        box.right > (row?.left ?? 0) &&
        box.left < (row?.right ?? window.innerWidth)
      ) {
        stop.focus({ preventScroll: true });
        if (row) stop.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
        if (document.activeElement === stop) return;
      }
    }
    if (window.scrollY > 0) {
      const visible = candidates(null).find((el) => {
        if (!el.closest("main") || el.matches(".card-more, [aria-disabled=true]")) return false;
        const box = el.getBoundingClientRect();
        return box.top >= top && box.bottom <= window.innerHeight && box.left >= 0 && box.right <= window.innerWidth;
      });
      if (visible) return visible.focus({ preventScroll: true });
    }
    focusFirst();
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
  function candidates(from, key) {
    const inMock = from?.closest?.("details.mock");
    // The alphabet fixed beside a library's posters is reached with Right (or
    // Tab), never by going up or down among them.
    const bar = document.querySelector(".jump-alphabet");
    const beside =
      bar && key !== "ArrowRight" && !bar.contains(from) && getComputedStyle(bar).position === "fixed" ? bar : null;
    return [...scope().querySelectorAll(focusable)].filter(
      (el) =>
        el !== from &&
        !beside?.contains(el) &&
        !el.closest(".skip-link, .shelf-controls, .feature-controls") &&
        shown(el) &&
        (inMock ? el.closest("details.mock") : !el.closest("details.mock")),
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
  const lastCard = new WeakMap();
  let railReturn;
  // The nearest target in the direction, preferring ones in line with where focus is.
  // Into the rail from the page, focus lands on where you are (the library or
  // page that's current), not on whatever happens to sit level with focus.
  // The logo is left out: Home, just below it, goes to the same place.
  function nearest(from, key) {
    const all = candidates(from, key).filter((el) => !el.closest(".rail-head, .card-more"));
    if (key === "ArrowRight" && part(from) === "rail" && all.includes(railReturn)) return railReturn;
    const remembered = (card) => {
      const saved = lastCard.get(card.closest(".poster-row"));
      return all.includes(saved) ? saved : card;
    };
    if (key === "ArrowDown" && from.matches(".home-feature .detail-link")) {
      const action = document.querySelector(".home-feature + .home-strip .home-strip-go");
      if (action) return action;
    }
    if (key === "ArrowUp" && from.closest(".home-feature + .home-strip")) {
      const feature = document.querySelector(".home-feature .hero-copy:not([inert]) .detail-link");
      if (feature) return feature;
    }
    const grid = from.closest(".grid");
    if (grid && from.matches(".entry")) {
      const y = from.getBoundingClientRect().top;
      const across = key === "ArrowLeft" || key === "ArrowRight";
      const cards = all.filter((el) => grid.contains(el) && el.matches(".entry"));
      const gap = (el) => (el.getBoundingClientRect().top - y) * (key === "ArrowUp" ? -1 : 1);
      const distance = across ? 0 : Math.min(...cards.map(gap).filter((d) => d > 4));
      const next = closest(
        from,
        key,
        cards.filter((el) => Math.abs(gap(el) - distance) < 4),
      );
      if (next) return next;
      // Past the last poster in a row: the alphabet, at the letter being read.
      if (key === "ArrowRight") {
        const bar = document.querySelector(".jump-alphabet");
        if (!bar || getComputedStyle(bar).position !== "fixed") return null;
        return bar.querySelector("[aria-current]:enabled") ?? bar.querySelector('[tabindex="0"]');
      }
      if (key === "ArrowLeft") return all.find((el) => part(el) === "rail" && el.hasAttribute("aria-current")) ?? null;
    }
    const shelf = from.closest(".movie-shelf");
    if (shelf && (key === "ArrowRight" || key === "ArrowLeft") && from.matches(".entry, .resume-card, .lo-face")) {
      const cards = all.filter(
        (el) =>
          shelf.contains(el) && el.matches(".entry, .resume-card, .lo-face") && !el.matches("[aria-disabled=true]"),
      );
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
    const strip = from.closest(".library-sections");
    if (strip && (key === "ArrowLeft" || key === "ArrowRight")) {
      const link = closest(
        from,
        key,
        all.filter((el) => strip.contains(el)),
      );
      if (link || key === "ArrowRight") return link;
    }
    const activeTab = document.querySelector(".library-sections [aria-current]");
    if (activeTab) {
      const first = [
        ...document.querySelectorAll("main .movie-shelf :is(.resume-card, .entry):not([aria-disabled=true])"),
      ].find(shown);
      if (first && key === "ArrowDown" && from.closest(".library-sections")) return remembered(first);
      if (key === "ArrowUp" && shelf && shelf.contains(first)) return activeTab;
    }
    const vertical = key === "ArrowUp" || key === "ArrowDown";
    const sets = reachable(from, key, all);
    for (const set of Array.isArray(sets[0]) ? sets : [sets]) {
      let found = closest(from, key, set);
      if (
        vertical &&
        found?.matches(".entry, .resume-card, .lo-face") &&
        found.closest(".poster-row") !== from.closest(".poster-row")
      )
        return remembered(found);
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
    // A button set inside a card goes back to its card: with Down from the
    // card's upper half, with Up from its lower half.
    if (key === "ArrowDown" || key === "ArrowUp") {
      const card = set.find((el) => {
        const r = el.getBoundingClientRect();
        if (r.top > c.top || r.left > c.left || r.right < c.right || r.bottom < c.bottom) return false;
        return (key === "ArrowDown") === cy < r.top + r.height / 2;
      });
      if (card) return card;
    }
    let best = null,
      bestScore = Infinity;
    for (const el of set) {
      const hero =
        (key === "ArrowUp" || key === "ArrowDown") && el.matches(".detail-link") && el.closest(".home-feature");
      const r = (hero || el).getBoundingClientRect();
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
      // Up reaches the link from directly below, or from the end of a short row.
      if (el.matches(".movie-shelf .heading a")) {
        if (key === "ArrowDown") continue;
        if (key === "ArrowUp" && overlap <= 0) {
          const row = from.closest(".poster-row");
          if (
            row &&
            r.left >= c.right &&
            el.closest(".movie-shelf")?.contains(row) &&
            [...row.querySelectorAll(".entry, .resume-card, .lo-face")]
              .filter(
                (card) => card.matches(focusable) && !card.matches(":disabled, [aria-disabled=true]") && shown(card),
              )
              .at(-1) === from
          )
            return el;
          continue;
        }
      }
      const score = Math.max(0, primary) + (overlap > 0 ? 0 : offset * 2);
      if (score < bestScore) {
        bestScore = score;
        best = el;
      }
    }
    return best;
  }
  // Keep the result only while its search page is mounted and the filter is unchanged.
  const lastResult = new WeakMap();
  function searchResult() {
    const head = document.querySelector("main .search-head");
    const saved = head && lastResult.get(head);
    if (saved && saved.query === location.hash && saved.link.isConnected && shown(saved.link)) return saved.link;
    return document.querySelector("main .search-head ~ .movie-shelf a[href]");
  }

  function move(el, key) {
    const previous = document.activeElement;
    if (previous instanceof HTMLElement && previous.matches("main .search-head ~ .movie-shelf a[href]")) {
      const head = document.querySelector("main .search-head");
      if (head) lastResult.set(head, { query: location.hash, link: previous });
    }
    const row = previous?.closest(".poster-row");
    if (row && previous.matches(".entry, .resume-card, .lo-face")) lastCard.set(row, previous);
    if (part(el) !== "rail") railReturn = null;
    else if (previous && part(previous) === "page") railReturn = previous;
    el.focus({ preventScroll: true });
    rememberField(previous);
    const vertical = key === "ArrowUp" || key === "ArrowDown";
    el.scrollIntoView({
      block: vertical ? "center" : "nearest",
      inline: "nearest",
      behavior: reduce() || (!vertical && el.closest(".poster-row")) ? "instant" : "smooth",
    });
  }
  // Keys a control keeps for itself. A controller's keys are made up by this
  // script, so a browser does nothing with them by itself: a radio leaves
  // with them like a button (A chooses it), and a text field's caret and a
  // range's value are moved here. A select is passed over: A opens it.
  function owns(el, key, pad) {
    if (!el || el === document.body) return false;
    const across = key === "ArrowLeft" || key === "ArrowRight";
    if (pad) return across && padAdjusts(el, key === "ArrowRight" ? 1 : -1);
    if (el.matches("textarea")) return true;
    // Choices in a row (radios, sliders) take Left and Right; Up and Down leave
    // them. A closed select takes none: OK opens it.
    if (el.matches("[role=slider], input[type=range], input[type=radio]")) return across;
    // A number has no caret and no parts: it gives up both.
    if (el.matches("input[type=number]")) return false;
    // A text field moves its caret, until the caret reaches the end it's moving to.
    if (el.matches("input:not([type=checkbox]):not([type=button]):not([type=submit])") && across) {
      try {
        if (el.selectionStart !== el.selectionEnd) return true;
        return (key === "ArrowRight") !== (getComputedStyle(el).direction === "rtl")
          ? el.selectionEnd < el.value.length
          : el.selectionStart > 0;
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
    if (el.matches("input[type=range]")) {
      const before = el.value;
      if (getComputedStyle(el).direction === "rtl") step *= -1;
      if (step > 0) el.stepUp();
      else el.stepDown();
      if (el.value === before) return false;
      el.dispatchEvent(new Event("input", { bubbles: true }));
      el.dispatchEvent(new Event("change", { bubbles: true }));
      return true;
    }
    if (el.matches("textarea, input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit])")) {
      let at;
      try {
        if (getComputedStyle(el).direction === "rtl") step *= -1;
        at = step > 0 ? el.selectionEnd : el.selectionStart;
        if (el.selectionStart !== el.selectionEnd) {
          el.setSelectionRange(at, at);
          return true;
        }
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
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    const pad = fromPad.has(e);
    const desktop = !on && !pad;
    if (desktop && e.key === "Tab") leaveArrows();
    if (desktop && (!arrows.includes(e.key) || e.shiftKey || e.isComposing || !browsing())) return;
    const here = document.activeElement;
    if (!desktop && here instanceof HTMLSelectElement && !here.multiple && here.size <= 1) {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        if (!e.repeat) openTvSelect(here);
        return;
      }
      if (arrows.includes(e.key)) e.preventDefault();
    }
    const menu = here?.closest(".tv-select");
    if (menu && arrows.includes(e.key)) {
      e.preventDefault();
      if (e.key === "ArrowUp" || e.key === "ArrowDown") {
        const buttons = [...menu.querySelectorAll("button")];
        buttons[buttons.indexOf(here) + (e.key === "ArrowDown" ? 1 : -1)]?.focus();
      }
      return;
    }
    const back = backKeys.has(e.key) || e.keyCode === 10009 || e.keyCode === 461;
    const player = document.querySelector("section.player:not([hidden]):not(.mini)");
    if (desktop) {
      const dialog = document.querySelector("dialog[open]");
      const program = dialog?.querySelector(".lv-dlg-actions");
      const guideExit = desktopArrows && e.key === "ArrowUp" && here?.closest('.lv-guide [aria-rowindex="1"]');
      const exit = fieldExit(here) || (desktopArrows && here?.matches("[data-nav-segments] input[type=radio]"));
      if (
        player ||
        (!exit && here?.closest("form, input")) ||
        (dialog && !program) ||
        (!guideExit && here?.closest(".lv-guide")) ||
        here?.closest(
          "textarea, select, [contenteditable], [role=slider], [role=tablist], [role=combobox], [role=listbox], [role=radiogroup], details.mock",
        )
      )
        return;
      if (!here || here === document.body || here.matches("main,h1")) {
        desktopArrows = true;
        e.preventDefault();
        resumeArrows();
        rememberField(here);
        return;
      }
      if (!exit && !(program && here.matches("h2")) && !here.matches("a[href], button, summary, [aria-current]"))
        return;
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
    const segments = here?.closest("[data-nav-segments]");
    if (
      e.key === "ArrowLeft" &&
      segments &&
      here ===
        [...segments.querySelectorAll("input[type=radio]:enabled")]
          .filter(shown)
          .at(getComputedStyle(segments).direction === "rtl" ? -1 : 0)
    ) {
      const link = candidates(here).find((el) => part(el) === "rail" && el.hasAttribute("aria-current"));
      if (link) {
        e.preventDefault();
        move(link, e.key);
        return;
      }
    }
    if (e.key === "ArrowDown" && here?.matches('[role="search"] input')) {
      const result = searchResult();
      if (result && shown(result)) {
        e.preventDefault();
        if (desktop) desktopArrows = true;
        move(result, e.key);
        return;
      }
    }
    if (here?.matches(".home-feature .detail-link") && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
      e.preventDefault();
      if (desktop) desktopArrows = true;
      const carousel = here.closest(".home-feature");
      const back = e.key === "ArrowLeft";
      const slide = new CustomEvent("bosh-slide", { cancelable: true, detail: back ? -1 : 1 });
      if (carousel.dispatchEvent(slide) && back) {
        const rail = candidates(here).filter((el) => part(el) === "rail" && !el.closest(".rail-head"));
        const link = rail.find((el) => el.hasAttribute("aria-current")) || rail[0];
        if (link) move(link, e.key);
      }
      return;
    }
    if (owns(here, e.key, pad)) {
      if (pad) e.preventDefault();
      return;
    }
    const from = here && here !== document.body && !here.matches("main") ? here : null;
    if (!from) {
      if (focusFirst()) e.preventDefault();
      return;
    }
    const next = nearest(from, e.key);
    if (!next && !(e.key === "ArrowRight" && from?.closest(".movie-shelf, .grid"))) return;
    e.preventDefault();
    if (desktop) desktopArrows = true;
    if (next) move(next, e.key);
  });
  // A page opens with focus on its first action, so the remote has somewhere to start.
  function focusFirst() {
    const here = document.activeElement;
    if (here && here !== document.body && !here.matches("main,h1") && shown(here)) return false;
    if (scope() !== document || playerOpen()) return false;
    // Where a page starts, when the rules below wouldn't find it.
    const task = document.querySelector("[data-tv-first]");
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
      // Settings and Account open on their area in the list.
      [...document.querySelectorAll(".settings-nav [aria-current=page]")].find(shown) ||
      candidates(null).find((el) => el.closest("main") && el.getAttribute("aria-disabled") !== "true");
    if (!first) {
      const controls = candidates(null);
      const fallback =
        controls.find((el) => part(el) === "rail" && el.hasAttribute("aria-current")) ||
        controls.find((el) => part(el) === "bar") ||
        controls.find((el) => part(el) === "rail" && !el.closest(".rail-head"));
      if (fallback) move(fallback, "ArrowLeft");
      return !!fallback;
    }
    first.focus({ preventScroll: true });
    if (first.matches(".action")) {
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
    desktopStop = null;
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
    if (
      playerOpen() &&
      !here?.closest(".tv-select") &&
      (nowhere || here.matches("section.player, .p-bar") || !here.closest("section.player"))
    ) {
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
      if (!on && saved !== "0") {
        on = true;
        document.documentElement.classList.add("tv");
        try {
          sessionStorage.setItem(key, "1");
        } catch {}
      }
      if (name !== "B" && !playerOpen()) {
        if (desktopStop && document.activeElement === document.body && scope() === document) {
          resumeArrows();
          return;
        }
        if (focusFirst()) return;
      }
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
  function controllers() {
    try {
      return [...(navigator.getGamepads?.() || [])].filter((pad) => pad?.connected && pad.mapping === "standard");
    } catch {
      // Embedded previews can deny access to controllers.
      return [];
    }
  }
  function inputs(pads) {
    const now = new Set();
    for (const pad of pads) {
      for (const [i, name] of buttons) if (pad.buttons[i]?.pressed) now.add(name);
      const [x = 0, y = 0] = pad.axes;
      if (x < -0.5) now.add("ArrowLeft");
      if (x > 0.5) now.add("ArrowRight");
      if (y < -0.5) now.add("ArrowUp");
      if (y > 0.5) now.add("ArrowDown");
    }
    return now;
  }
  function poll(time) {
    const pads = document.hidden ? [] : controllers();
    if (!pads.length) {
      polling = false;
      held.clear();
      return;
    }
    const now = inputs(pads);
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
  // A connection only starts polling. Ignore buttons already held until release.
  function wake(event) {
    if (document.hidden) return;
    const pads = controllers();
    if (!pads.length) return;
    const added = event?.gamepad;
    const active = added ? pads.filter((pad) => pad.index === added.index) : pads;
    for (const name of inputs(active)) if (!held.has(name)) held.set(name, Infinity);
    if (!polling) {
      polling = true;
      requestAnimationFrame(poll);
    }
  }
  addEventListener("gamepadconnected", wake);
  document.addEventListener("visibilitychange", wake);
  wake();
})();
