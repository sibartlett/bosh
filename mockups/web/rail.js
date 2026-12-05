// Collapsing the sidebar to its icons (DESIGN.md → The shell → Collapsing
// the sidebar). Loaded in the <head>, so the sidebar draws at its width with
// no jump. Styles are rail.css.
//
// The choice is this browser's, like Light or dark: it depends on the window,
// not the person (bosh-sidebar in local storage: "expanded" or "collapsed").
// Until someone chooses, the sidebar follows the window: collapsed below
// 1024px wide where there's a pointer that hovers (so its names can show
// beside the icons), expanded from there and on touch screens. It applies from 681px; phones have the
// bottom bar and TV browsers their own icon rail (tv.css), with no control.
(() => {
  const key = "bosh-sidebar";
  const root = document.documentElement;
  const narrow = matchMedia("(max-width: 1023px) and (hover: hover) and (pointer: fine)");
  let choice = null;
  try {
    choice = localStorage.getItem(key);
  } catch {}
  if (choice !== "expanded" && choice !== "collapsed") choice = null;
  // A short window (a phone on its side) keeps to the icons whatever was chosen, so the page gets the
  // width its rows need; the choice stands for when the window is tall again.
  const short = matchMedia("(min-width: 681px) and (max-height: 500px)");
  const collapsed = () => short.matches || (choice ? choice === "collapsed" : narrow.matches);

  let toggle = null,
    rail = null;
  const apply = () => {
    if (collapsed()) root.dataset.rail = "collapsed";
    else delete root.dataset.rail;
    if (!toggle) return;
    const open = !collapsed();
    toggle.setAttribute("aria-expanded", String(open));
    toggle.setAttribute("aria-label", open ? "Collapse sidebar" : "Expand sidebar");
  };
  apply();
  narrow.addEventListener("change", () => {
    if (!choice) {
      apply();
      settled();
    }
  });
  short.addEventListener("change", () => {
    apply();
    settled();
  });

  const reduce = matchMedia("(prefers-reduced-motion: reduce)");
  const mac = /Mac|iPhone|iPad|iPod/.test(navigator.userAgentData?.platform || navigator.platform);
  let moving,
    ended = null;
  function set(next) {
    hideTip();
    showing = false;
    choice = next;
    try {
      if (next) localStorage.setItem(key, next);
      else localStorage.removeItem(key);
    } catch {}
    clearTimeout(moving);
    if (ended) root.removeEventListener("transitionend", ended);
    ended = null;
    if (reduce.matches) {
      delete root.dataset.railMoving;
      apply();
      settled();
      return;
    }
    root.dataset.railMoving = "";
    apply();
    // Done when the column's transition ends, or a little after it should
    // have, whichever comes first.
    const done = () => {
      clearTimeout(moving);
      root.removeEventListener("transitionend", ended);
      ended = null;
      delete root.dataset.railMoving;
      settled();
    };
    ended = (e) => {
      if (e.target === document.body && e.propertyName === "grid-template-columns") done();
    };
    root.addEventListener("transitionend", ended);
    moving = setTimeout(done, 400);
  }
  // Once the column has its new width: what draws to the page's width (the
  // Activity charts) redraws, as for a window resize, and keyboard focus in
  // the sidebar gets its label if it wants one now. The client would watch
  // its own size instead (a ResizeObserver).
  function settled() {
    dispatchEvent(new Event("resize"));
    const el = document.activeElement;
    if (rail?.contains(el) && wants(el) && el.matches(":focus-visible")) showTip(el);
    else hideTip();
  }

  // The label beside the toggle or a collapsed destination: on hover after a
  // moment, then at once moving from one icon to the next; at once on
  // keyboard focus. Escape puts it away until the pointer leaves that icon.
  let tip = null,
    tipFor = null,
    showing = false,
    dismissed = null,
    wait;
  function hideTip() {
    clearTimeout(wait);
    if (tip) tip.hidden = true;
    tipFor = null;
  }
  const nameOf = (el) => (el.querySelector(".rail-name")?.textContent || el.getAttribute("aria-label") || "").trim();
  function tipText(el) {
    const safe = nameOf(el).replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);
    return el === toggle ? `${safe}<kbd>[</kbd>` : safe;
  }
  function wants(el) {
    if (!el || !rail || root.classList.contains("tv") || innerWidth <= 680) return false;
    return rail.contains(el) && (el === toggle || (collapsed() && el.matches("a[href]")));
  }
  function place(el) {
    const r = el.getBoundingClientRect(),
      edge = rail.getBoundingClientRect().right;
    tip.style.left = `${edge + 8}px`;
    tip.style.top = `${r.top + r.height / 2}px`;
  }
  function showTip(el) {
    if (!tip || !nameOf(el)) return;
    tip.innerHTML = tipText(el);
    place(el);
    tip.hidden = false;
    tipFor = el;
    showing = true;
  }

  function keyed(e) {
    // The key as typed, so layouts that need AltGr (Ctrl+Alt on Windows) or
    // Option on a Mac for [ still work; never with Cmd, Ctrl alone, or Alt
    // alone off a Mac (those belong to the browser).
    const altGr =
      e.getModifierState?.("AltGraph") || (!mac && e.ctrlKey && e.altKey) || (mac && e.altKey && !e.ctrlKey);
    if (e.key !== "[" || e.repeat || e.metaKey || e.defaultPrevented) return;
    // A short window keeps to the icons: the key changes nothing, so it keeps the choice as it was.
    if (short.matches) return;
    if (!altGr && (e.ctrlKey || e.altKey)) return;
    if (e.target.closest?.('input,textarea,select,[contenteditable],dialog[open],[aria-modal="true"]')) return;
    // An open menu is placed beside its button; moving the page would leave it behind.
    if (document.querySelector("[popover]:popover-open, dialog[open]")) return;
    if ([...document.querySelectorAll('[aria-modal="true"]')].some((m) => m.checkVisibility())) return;
    if (/^#(play|live\/watch)\//.test(location.hash)) return;
    if (root.classList.contains("tv") || innerWidth <= 680) return;
    e.preventDefault();
    set(collapsed() ? "expanded" : "collapsed");
  }

  document.addEventListener("DOMContentLoaded", () => {
    toggle = document.querySelector(".rail-toggle");
    rail = document.querySelector(".rail");
    if (!toggle || !rail) return;
    tip = document.createElement("div");
    tip.className = "rail-tip";
    tip.setAttribute("aria-hidden", "true");
    tip.hidden = true;
    document.body.append(tip);
    apply();
    toggle.addEventListener("click", () => {
      if (!short.matches) set(collapsed() ? "expanded" : "collapsed");
    });
    document.addEventListener("keydown", keyed);
    document.addEventListener("keydown", (e) => {
      if (e.key !== "Escape" || !tipFor) return;
      dismissed = tipFor;
      showing = false;
      hideTip();
    });

    rail.addEventListener("pointerover", (e) => {
      if (e.pointerType === "touch") return;
      const el = e.target.closest("a[href], button");
      if (el !== dismissed) dismissed = null;
      if (!wants(el) || el === dismissed) {
        hideTip();
        showing = false;
        return;
      }
      if (el === tipFor) return;
      clearTimeout(wait);
      if (showing) showTip(el);
      else wait = setTimeout(() => showTip(el), 350);
    });
    rail.addEventListener("pointerleave", () => {
      hideTip();
      showing = false;
      dismissed = null;
    });
    rail.addEventListener("focusin", (e) => {
      const el = e.target.closest("a[href], button");
      if (wants(el) && el.matches(":focus-visible")) showTip(el);
      else hideTip();
    });
    rail.addEventListener("focusout", (e) => {
      if (e.target === dismissed && !dismissed.matches(":hover")) dismissed = null;
      if (!rail.contains(e.relatedTarget)) {
        hideTip();
        showing = false;
      }
    });
    // The label follows its icon when the nav scrolls it into view, or the
    // window's height moves the foot; it goes when the icon is out of sight.
    const follow = () => {
      if (!tipFor) return;
      const r = tipFor.getBoundingClientRect(),
        box = (tipFor.closest("nav") || rail).getBoundingClientRect();
      if (!wants(tipFor) || r.bottom <= box.top || r.top >= box.bottom) hideTip();
      else place(tipFor);
    };
    addEventListener("scroll", follow, true);
    addEventListener("resize", follow);
    addEventListener("hashchange", () => {
      hideTip();
      showing = false;
    });
  });

  // The mockup's panel: forget the choice, to see the sidebar follow the window.
  addEventListener("load", () => {
    if (typeof addMock !== "function") return;
    const box = addMock(
      "Sidebar",
      '<label><input type="checkbox"> Follows the window (no choice kept)</label>',
    ).querySelector("input");
    const show = () => {
      box.checked = !choice;
    };
    show();
    box.addEventListener("change", () => set(box.checked ? null : collapsed() ? "collapsed" : "expanded"));
    toggle?.addEventListener("click", show);
    document.addEventListener("keydown", () => setTimeout(show));
  });

  window.boshRail = {
    set,
    get choice() {
      return choice;
    },
    collapsed,
  };
})();
