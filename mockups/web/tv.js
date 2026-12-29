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
    document.documentElement.classList.remove("arrows");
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
  const across = (key) => key === "ArrowLeft" || key === "ArrowRight";
  const vertical = (key) => key === "ArrowUp" || key === "ArrowDown";
  const rtl = (el) => getComputedStyle(el).direction === "rtl";
  // Toward the sidebar: Left, or Right where the page reads right to left.
  const outward = (key) => key === (rtl(document.documentElement) ? "ArrowRight" : "ArrowLeft");
  const inward = (key) => across(key) && !outward(key);
  const railHere = () => [...document.querySelectorAll(".rail [aria-current]")].find(shown);
  // When each dialog and menu opened: the arrows and Back are for the last.
  const openedAt = new WeakMap();
  let openings = 0;
  document.addEventListener(
    "beforetoggle",
    (e) => {
      if (e.newState === "open") openedAt.set(e.target, ++openings);
    },
    true,
  );
  const lastOpened = (selector) =>
    [...document.querySelectorAll(selector)].reduce(
      (last, el) => (last && (openedAt.get(last) ?? 0) > (openedAt.get(el) ?? 0) ? last : el),
      null,
    );
  // Where the arrows can go: the open menu or dialog, else the page (not the mockup panel).
  function scope() {
    const open = lastOpened("dialog[open], [popover]:popover-open");
    return open || document.querySelector("section.player:not([hidden]):not(.mini) .p-queue:not([hidden])") || document;
  }
  function candidates(from, key) {
    const inMock = from?.closest?.("details.mock");
    // The alphabet fixed beside a library's posters is reached with Right (or
    // Tab), never by going up or down among them.
    const bar = document.querySelector(".jump-alphabet");
    const beside =
      bar && !inward(key) && !bar.contains(from) && getComputedStyle(bar).position === "fixed" ? bar : null;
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
  // the toolbar with Up from the top of the page. So does the list of areas
  // beside Settings' and Account's pages: Left reaches it from the page, on
  // the area you're in, and Right returns.
  const areas = ".settings-page:not(.at-index) > .settings-nav";
  const playerPanel = ".p-help, .p-details";
  const part = (el) =>
    el.closest(".rail") ? "rail" : el.closest(".toolbar") ? "bar" : el.closest(areas) ? "list" : "page";
  const currentArea = () => [...document.querySelectorAll(`:is(${areas}) [aria-current=page]`)].find(shown);
  // The parts a key can go to, the first with something that way winning.
  function reachable(from, key, all) {
    if (from.closest("[popover], dialog, details.mock")) return [all];
    const player = from.closest("section.player:not(.mini)");
    // Its help and details keep the arrows while they're read.
    if (player) return [all.filter((el) => (from.closest(playerPanel) || player).contains(el))];
    const here = part(from);
    const of = (...parts) => all.filter((el) => parts.includes(part(el)));
    if (across(key)) {
      if (here === "bar") return [of("bar"), outward(key) ? of("rail") : []];
      if (outward(key)) return here === "page" ? [of("page", "list", "rail")] : [of("rail")];
      return here === "rail" ? [of("list", "page")] : [of("page")];
    }
    if (here === "bar") return key === "ArrowUp" ? [] : [of("page"), of("list")];
    return key === "ArrowUp" ? [of(here), of("bar")] : [of(here)];
  }

  /* ---------- Rows: Settings' and Account's forms, Activity's Tasks, and every dialog's ---------- */
  // Up and Down go to the row above or below, Left and Right along the row
  // and no further, so every control is reached whatever the distances.
  const rowsArea = (el) =>
    el.closest("dialog, [popover]")
      ? el.closest("dialog:not(.tv-select):not(:has(.lv-dlg-actions))")
      : el.closest(".settings-page:not(.at-index) > .settings-body, .act[data-nav-rows]");
  const cameFrom = new WeakMap();
  // Into tabs or a set of choices: the one that's current, not the nearest.
  function currentOf(start) {
    const group = start?.matches("nav a, input[type=radio]") && start.closest("nav, [role=radiogroup], fieldset");
    if (!group) return start;
    const own = start.matches("input") ? `input[name="${CSS.escape(start.name)}"]:checked` : "a[aria-current]";
    return [...group.querySelectorAll(own)].find(shown) || start;
  }
  function rowsOf(area, from) {
    const boxes = [...area.querySelectorAll(focusable)]
      .filter((el) => el === from || (shown(el) && !el.matches("[aria-disabled=true]")))
      .map((el) => ({ el, r: el.getBoundingClientRect() }))
      .sort((a, b) => a.r.top - b.r.top || a.r.left - b.r.left);
    const rows = [];
    for (const box of boxes) {
      const row = rows.find(([first]) => {
        const overlap = Math.min(first.r.bottom, box.r.bottom) - Math.max(first.r.top, box.r.top);
        return overlap > Math.min(first.r.height, box.r.height) / 2;
      });
      if (row) row.push(box);
      else rows.push([box]);
    }
    for (const row of rows) row.sort((a, b) => a.r.left - b.r.left);
    return rows;
  }
  // The control to go to, null to stay, undefined to leave the rows.
  function alongRows(from, key) {
    const area = rowsArea(from);
    if (!area) return undefined;
    const dialog = area.matches("dialog");
    // From a part's heading, where focus goes when what it had is gone: into the row below it, or above.
    if (!from.matches(focusable)) {
      if (dialog || across(key) || !from.matches("h2")) return undefined;
      const top = from.getBoundingClientRect().top;
      const all = rowsOf(area, from);
      const to =
        key === "ArrowDown"
          ? all.find((row) => row[0].r.top >= top - 1)
          : all.findLast((row) => row[0].r.bottom <= top + 1);
      return to?.[0].el;
    }
    const all = rowsOf(area, from);
    const at = all.findIndex((row) => row.some((box) => box.el === from));
    const i = all[at].findIndex((box) => box.el === from);
    if (across(key)) {
      const next = all[at][i + (key === "ArrowRight" ? 1 : -1)];
      if (next) return next.el;
      return outward(key) && !dialog ? currentArea() || railHere() || null : null;
    }
    const to = all[at + (key === "ArrowDown" ? 1 : -1)];
    if (!to) return dialog ? null : undefined;
    const c = from.getBoundingClientRect();
    const back = cameFrom.get(from);
    const returned = back && back.key !== key && to.find((box) => box.el === back.el);
    const score = ({ r }) => {
      const overlap = Math.min(r.right, c.right) - Math.max(r.left, c.left);
      return overlap > 0 ? -overlap / Math.min(r.width, c.width) : Math.abs(r.left - c.left) + 1;
    };
    let target = (returned || to.reduce((best, box) => (score(box) < score(best) ? box : best))).el;
    if (!returned && !target.closest("nav, [role=radiogroup], fieldset")?.contains(from)) target = currentOf(target);
    cameFrom.set(target, { key, el: from });
    return target;
  }

  /* ---------- Reading past the last control ---------- */
  const topOfPage = () => Math.max(0, document.querySelector(".toolbar")?.getBoundingClientRect().bottom ?? 0);
  // Whether anything written or drawn in el lies past the edge: a page's box
  // fills the window, so it says nothing.
  function past(el, edge, down) {
    const r = el.getBoundingClientRect();
    const sized = r.width > 1 && r.height > 1;
    if (sized && !(down ? r.bottom > edge + 1 : r.top < edge - 1)) return false;
    if (!el.childElementCount || [...el.childNodes].some((n) => n.nodeType === 3 && n.nodeValue.trim()))
      return sized && getComputedStyle(el).visibility !== "hidden";
    const inside = [...el.children];
    if (down) inside.reverse();
    return inside.some((child) => past(child, edge, down));
  }
  let readFrom = null;
  // Scrolls a step from el: its own box, in a dialog or the page, else the page.
  function scrollStep(el, key) {
    if (!vertical(key) || part(el) !== "page") return false;
    const down = key === "ArrowDown";
    const step = (height) => (down ? 1 : -1) * Math.min(height * 0.4, 120);
    const top = el.closest(`dialog, [popover], .p-queue, ${playerPanel}`) || el.closest("main");
    for (let box = el; box && top?.contains(box); box = box.parentElement) {
      if (box.scrollHeight <= box.clientHeight + 1 || !/auto|scroll/.test(getComputedStyle(box).overflowY)) continue;
      if (down ? box.scrollTop + box.clientHeight >= box.scrollHeight - 1 : box.scrollTop <= 0) continue;
      box.scrollBy({ top: step(box.clientHeight) });
      readFrom = el;
      return true;
    }
    if (!top?.matches("main") || !past(top, down ? innerHeight : topOfPage(), down)) return false;
    scrollBy({ top: step(innerHeight) });
    readFrom = el;
    return true;
  }
  const outOfSight = (el, down) => {
    const r = el.getBoundingClientRect();
    return down ? r.bottom > innerHeight + 1 : r.top < topOfPage() - 1;
  };
  // What a disclosure opened below it, when there's nothing in it to focus.
  function opened(el) {
    const box = el.matches("details[open] > summary")
      ? el.parentElement
      : el.getAttribute("aria-expanded") === "true" &&
        document.getElementById(el.getAttribute("aria-controls") || "none");
    if (!box || box.matches("[popover], dialog") || !shown(box)) return null;
    return [...box.querySelectorAll(focusable)].some((x) => x !== el && shown(x)) ? null : box;
  }
  function reads(el, key) {
    if (!vertical(key)) return false;
    const down = key === "ArrowDown";
    const box = down && opened(el);
    return ((el === readFrom && outOfSight(el, down)) || (box && outOfSight(box, true))) && scrollStep(el, key);
  }
  const lastCard = new WeakMap();
  let railReturn, listReturn;
  // The nearest target in the direction, preferring ones in line with where focus is.
  // Into the rail from the page, focus lands on where you are (the library or
  // page that's current), not on whatever happens to sit level with focus.
  // The logo is left out: Home, just below it, goes to the same place.
  function nearest(from, key) {
    const all = candidates(from, key).filter((el) => !el.closest(".rail-head, .card-more"));
    if (inward(key) && part(from) === "rail") {
      const back = all.includes(railReturn) ? currentOf(railReturn) : currentArea();
      if (back) return back;
    }
    if (inward(key) && part(from) === "list") {
      const back = all.includes(listReturn)
        ? listReturn
        : all.find((el) => el.closest(".settings-body") && !el.closest(".area-head"));
      return back ? currentOf(back) : null;
    }
    if (key === "ArrowDown" && part(from) === "bar" && currentArea()) return currentArea();
    // The rail is one column. Its list scrolls under the foot, so what's drawn nearest isn't always what's next.
    if (vertical(key) && part(from) === "rail") {
      const way = key === "ArrowDown" ? Node.DOCUMENT_POSITION_FOLLOWING : Node.DOCUMENT_POSITION_PRECEDING;
      const ahead = all.filter((el) => part(el) === "rail" && from.compareDocumentPosition(el) & way);
      return ahead.at(key === "ArrowDown" ? 0 : -1) ?? null;
    }
    const row = alongRows(from, key);
    if (row !== undefined) return row;
    // A library's own row of tools moves sideways along it, however far apart they are.
    const tools = across(key) && from.closest(".cl-tabtools, .movie-filters");
    if (tools) {
      const next = closest(
        from,
        key,
        // A desktop's arrows would stop in a dropdown, which keeps them.
        all.filter((el) => tools.contains(el) && (on || padMode || !el.matches("select"))),
      );
      return next || (outward(key) ? railHere() || null : null);
    }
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
      const cards = all.filter((el) => grid.contains(el) && el.matches(".entry"));
      const gap = (el) => (el.getBoundingClientRect().top - y) * (key === "ArrowUp" ? -1 : 1);
      const distance = across(key) ? 0 : Math.min(...cards.map(gap).filter((d) => d > 4));
      const next = closest(
        from,
        key,
        cards.filter((el) => Math.abs(gap(el) - distance) < 4),
      );
      if (next) return next;
      // Past the last poster in a row: the alphabet, at the letter being read.
      if (inward(key)) {
        const bar = document.querySelector(".jump-alphabet");
        if (!bar || getComputedStyle(bar).position !== "fixed") return null;
        return bar.querySelector("[aria-current]:enabled") ?? bar.querySelector('[tabindex="0"]');
      }
      if (outward(key)) return railHere() ?? null;
    }
    const shelf = from.closest(".movie-shelf");
    if (shelf && across(key) && from.matches(".entry, .resume-card, .lo-face")) {
      // One that can't play is a stop as well: pressing it says why, and it can be removed.
      const cards = all.filter((el) => shelf.contains(el) && el.matches(".entry, .resume-card, .lo-face"));
      const adjacent = closest(from, key, cards);
      if (adjacent || inward(key)) return adjacent;
      return (
        railHere() ||
        closest(
          from,
          key,
          all.filter((el) => part(el) === "rail"),
        )
      );
    }
    const strip = from.closest(".library-sections");
    if (strip && across(key)) {
      const link = closest(
        from,
        key,
        all.filter((el) => strip.contains(el)),
      );
      if (link || inward(key)) return link;
    }
    const activeTab = document.querySelector(".library-sections [aria-current]");
    if (activeTab) {
      // A remote passes no tool on its way down. A desktop's dropdown keeps the arrows, so they'd stop there.
      const sort = key === "ArrowDown" && from.closest(".library-sections") && (on || padMode);
      const tool = sort && all.find((el) => el.closest(".cl-tabtools"));
      if (tool) return tool;
      const first = [
        ...document.querySelectorAll("main .movie-shelf :is(.resume-card, .entry):not([aria-disabled=true])"),
      ].find(shown);
      if (first && key === "ArrowDown" && from.closest(".library-sections")) return remembered(first);
      if (key === "ArrowUp" && shelf && shelf.contains(first)) return activeTab;
    }
    for (const set of reachable(from, key, all)) {
      let found = closest(from, key, set);
      if (
        vertical(key) &&
        found?.matches(".entry, .resume-card, .lo-face") &&
        found.closest(".poster-row") !== from.closest(".poster-row")
      )
        return remembered(found);
      // Into a row of tabs, focus lands on the chosen one (a show's season), not the nearest.
      const tabs = found?.closest("[role=tablist]");
      if (tabs && !from.closest("[role=tablist]")) found = tabs.querySelector("[aria-selected=true]") || found;
      if (found && outward(key) && part(from) !== part(found)) {
        if (part(found) === "rail") return railHere() || found;
        if (part(found) === "list") return currentArea() || found;
      }
      // Enter at the guide's tab stop (initially on now), not whichever
      // program happens to line up with the filter above it.
      const guide = found?.closest("[data-lv-guide]");
      if (guide && key === "ArrowDown" && !guide.contains(from))
        return guide.querySelector('.lv-cell[tabindex="0"], .lv-chan :is(a, button)[tabindex="0"]') || found;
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
              .filter((card) => card.matches(focusable) && !card.matches(":disabled") && shown(card))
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

  // On a TV the list of areas stays put and scrolls on its own (tv.css), so the page opens at its top:
  // with its group's name above a group's first, some of the next one under it, and to the list's own ends from its first and last.
  let listAt = 0;
  function showInList(link) {
    const list = link.closest(".settings-nav");
    const group = link.closest("ul");
    const links = [...list.querySelectorAll("a")];
    const top = group.querySelector("a") === link ? group.previousElementSibling : link;
    const box = list.getBoundingClientRect();
    const zoom = box.height / list.offsetHeight || 1;
    const above = (top.getBoundingClientRect().top - box.top) / zoom - 12;
    const below =
      (link.getBoundingClientRect().bottom - box.bottom) / zoom + parseFloat(getComputedStyle(list).paddingBottom);
    if (link === links[0]) list.scrollTop = 0;
    else if (link === links.at(-1)) list.scrollTop = list.scrollHeight;
    else list.scrollTop += Math.min(0, above) || Math.max(0, below);
    listAt = list.scrollTop;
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
    else if (previous && part(previous) !== "rail") railReturn = previous;
    if (part(el) === "page") listReturn = null;
    else if (part(el) === "list" && previous && part(previous) === "page") listReturn = previous;
    el.focus({ preventScroll: true });
    rememberField(previous);
    // Out of the list with nothing chosen: back to the area you're in.
    if (on && previous && part(previous) === "list" && part(el) !== "list") showInList(currentArea() || previous);
    // Logs fits the screen: out of its lines, the page stays at its top.
    const fits = on && el.closest(".settings-page:has(.lg-pane)") && !el.closest(".lg-pane");
    if (fits) scrollTo({ top: 0, behavior: "instant" });
    if (on && part(el) === "list") return showInList(el);
    if (fits) return el.scrollIntoView({ block: "nearest", behavior: "instant" });
    el.scrollIntoView({
      // Logs' lines scroll in an area that fits the screen.
      block: vertical(key) && !el.closest(".lg-scroll") ? "center" : "nearest",
      inline: "nearest",
      behavior: reduce() || (!vertical(key) && el.closest(".poster-row")) ? "instant" : "smooth",
    });
  }
  // Keys a control keeps for itself. A controller's keys are made up by this
  // script, so a browser does nothing with them by itself: a radio leaves
  // with them like a button (A chooses it), and a text field's caret and a
  // range's value are moved here. A select is passed over: A opens it.
  const parted = "input:is([type=date], [type=time], [type=datetime-local], [type=month], [type=week])";
  // The date or time field OK is editing, and the text box whose caret couldn't move that way.
  let editing = null,
    stuck = null;
  document.addEventListener("focusout", () => (editing = null));
  function owns(el, key, pad) {
    if (!el || el === document.body) return false;
    if (pad) return across(key) && padAdjusts(el, key === "ArrowRight" ? 1 : -1);
    if (el.matches("textarea") && !across(key)) {
      const end = key === "ArrowUp" ? 0 : el.value.length;
      return el !== stuck && !(el.selectionStart === el.selectionEnd && el.selectionEnd === end);
    }
    // Its arrows leave a date or a time until OK starts editing its parts.
    if (el.matches(parted)) return el === editing;
    // Choices side by side take a remote's Left and Right up to their ends; past
    // those, and from ones one above another, the arrow leaves. A desktop's are the browser's.
    if (el.matches("input[type=radio]")) return across(key) && (!on || choiceBeside(el, key));
    // Sliders take Left and Right; Up and Down leave them. A closed select takes none: OK opens it.
    if (el.matches("[role=slider], input[type=range]")) return across(key);
    // A number has no caret and no parts: it gives up both.
    if (el.matches("input[type=number]")) return false;
    // A text field moves its caret, until the caret reaches the end it's moving to.
    if (el.matches("textarea, input:not([type=checkbox]):not([type=button]):not([type=submit])") && across(key)) {
      try {
        if (el.selectionStart !== el.selectionEnd) return true;
        return (key === "ArrowRight") !== (getComputedStyle(el).direction === "rtl")
          ? el.selectionEnd < el.value.length
          : el.selectionStart > 0;
      } catch {
        return true;
      }
    }
    if (el.closest("[role=tablist], [role=radiogroup]") && across(key)) return true;
    return false;
  }
  /** Whether another choice of the same set is drawn beside `el` that way. */
  function choiceBeside(el, key) {
    const c = el.getBoundingClientRect();
    return [...document.querySelectorAll(`input[type=radio][name="${CSS.escape(el.name)}"]:enabled`)].some((other) => {
      const r = other.getBoundingClientRect();
      const level = Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top) > Math.min(r.height, c.height) / 2;
      return other !== el && shown(other) && level && (key === "ArrowRight" ? r.left > c.left : r.left < c.left);
    });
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
    if (!desktop && !pad && e.key === "Enter" && here?.matches(parted)) {
      e.preventDefault();
      if (!e.repeat) editing = editing === here ? null : here;
      return;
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
      if (
        !arrows.includes(e.key) ||
        !player.contains(here) ||
        here === player ||
        (here.matches(".p-bar") && across(e.key))
      )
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
      else scrollStep(here, e.key);
      return;
    }
    if (back) {
      e.preventDefault();
      const open = lastOpened("[popover]:popover-open");
      const dialog = lastOpened("dialog[open]");
      // The folder picker opens in place, and closes on Escape.
      const picker = (dialog || document).querySelector(".lf-picker");
      if (open?.matches("#device-picker.showing-group")) {
        open.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
      } else if (open) open.hidePopover();
      else if (picker)
        picker.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
      // As Escape does: a dialog with changes asks before it closes.
      else if (dialog && dialog.dispatchEvent(new Event("cancel", { cancelable: true }))) dialog.close();
      else history.back();
      return;
    }
    if (!arrows.includes(e.key)) return;
    const segments = here?.closest("[data-nav-segments]");
    if (
      outward(e.key) &&
      segments &&
      !segments.closest(".settings-body, dialog") &&
      here === [...segments.querySelectorAll("input[type=radio]:enabled")].filter(shown).at(0)
    ) {
      const link = railHere();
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
    if (here?.matches(".home-feature .detail-link") && across(e.key)) {
      e.preventDefault();
      if (desktop) desktopArrows = true;
      const carousel = here.closest(".home-feature");
      const back = outward(e.key);
      const slide = new CustomEvent("bosh-slide", { cancelable: true, detail: back ? -1 : 1 });
      if (carousel.dispatchEvent(slide) && back) {
        const rail = candidates(here).filter((el) => part(el) === "rail" && !el.closest(".rail-head"));
        const link = railHere() || rail[0];
        if (link) move(link, e.key);
      }
      return;
    }
    moveFrom(e, here, pad, desktop);
  });
  // Arrows that moved focus mark it alone, not the card under a resting pointer too (tv.css).
  document.addEventListener("keydown", (e) => {
    if (e.key === "Tab") document.documentElement.classList.remove("arrows");
    else if (arrows.includes(e.key) && e.defaultPrevented) document.documentElement.classList.add("arrows");
  });
  // Down into Logs' lines while they're followed: the newest, not the one level with the bar.
  function intoLines(from, found, key) {
    const lines = key === "ArrowDown" && found?.closest(".lg-pane:not(.is-behind) .lg-scroll");
    return lines && !lines.contains(from) ? [...lines.querySelectorAll(".lg-row")].at(-1) || found : found;
  }
  function moveFrom(e, here, pad, desktop) {
    // Selecting text with Shift, the arrow is the field's even at its end.
    if (!pad && e.shiftKey && here?.matches("input, textarea") && here.selectionStart !== null) return;
    if (owns(here, e.key, pad)) {
      if (pad) e.preventDefault();
      else if (here.matches("textarea") && !across(e.key)) {
        // On its first or last line the caret stays where it is, and the arrow leaves.
        const { selectionStart, selectionEnd } = here;
        setTimeout(() => {
          if (document.activeElement !== here) return;
          if (here.selectionStart !== selectionStart || here.selectionEnd !== selectionEnd) return;
          stuck = here;
          moveFrom(e, here, pad, desktop);
          stuck = null;
        });
      }
      return;
    }
    const from = here && here !== document.body && !here.matches("main") ? here : null;
    if (!from) {
      if (focusFirst()) e.preventDefault();
      return;
    }
    const read = reads(from, e.key);
    const next = read ? null : intoLines(from, nearest(from, e.key), e.key);
    // Nothing that way: what's left of the page to read, for arrows already in use.
    if (!next && !read && !(on || padMode || desktopArrows) && !(inward(e.key) && from.closest(".movie-shelf, .grid")))
      return;
    e.preventDefault();
    if (desktop) desktopArrows = true;
    if (next) move(next, e.key);
    else if (!read) scrollStep(from, e.key);
  }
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
        ".home-feature .hero-copy:not([inert]) .detail-link, main .action:not([aria-disabled=true]), main .profile-choice",
      ) ||
      document.querySelector(".recent-list a, .library-head .section-links [aria-current=page]") ||
      // Settings and Account open on their area in the list.
      [...document.querySelectorAll(".settings-nav [aria-current=page]")].find(shown) ||
      candidates(null).find((el) => el.closest("main") && el.getAttribute("aria-disabled") !== "true");
    if (!first) {
      const controls = candidates(null);
      const fallback =
        railHere() ||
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
        // The link back isn't left cut by the top bar: it goes on until that's under the bar whole.
        const back = document.querySelector("main .back")?.getBoundingClientRect();
        const bar = topOfPage();
        const by = scrollY > 0 && back && back.top < bar ? Math.ceil(back.bottom - bar) : 0;
        if (by > 0 && first.getBoundingClientRect().top - by >= bar + 12) scrollBy({ top: by, behavior: "instant" });
      };
      reveal();
      document.fonts.ready.then(reveal);
    }
    // Drawn anew, the list keeps its place.
    if (on && part(first) === "list") {
      first.closest(".settings-nav").scrollTop = listAt;
      showInList(first);
    } else if (first.closest(".settings-nav")) {
      // A long list's last areas start below the screen: scrolled up, with room for the ring.
      const below = Math.ceil(first.getBoundingClientRect().bottom + 12 - innerHeight);
      if (below > 0) scrollBy({ top: below, behavior: "instant" });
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
      // Start shows the player's controls, with focus on Play (the cast button, on a device's remote) if it was nowhere.
      const player = playerOpen();
      if (!player) return;
      player.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
      const here = document.activeElement;
      if (!here || here === document.body || here === player)
        (player.querySelector(".p-play") ?? player.querySelector('[data-lv-p="cast"]'))?.focus();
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
