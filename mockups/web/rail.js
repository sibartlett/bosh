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
  const key = 'bosh-sidebar';
  const root = document.documentElement;
  const narrow = matchMedia('(max-width: 1023px) and (hover: hover) and (pointer: fine)');
  let choice = null;
  try { choice = localStorage.getItem(key); } catch {}
  if (choice !== 'expanded' && choice !== 'collapsed') choice = null;
  const collapsed = () => (choice ? choice === 'collapsed' : narrow.matches);

  let toggle = null;
  const apply = () => {
    if (collapsed()) root.dataset.rail = 'collapsed'; else delete root.dataset.rail;
    if (!toggle) return;
    const open = !collapsed();
    toggle.setAttribute('aria-expanded', String(open));
    toggle.querySelector('.rail-name').textContent = open ? 'Collapse sidebar' : 'Expand sidebar';
  };
  apply();
  narrow.addEventListener('change', () => { if (!choice) apply(); });

  const reduce = matchMedia('(prefers-reduced-motion: reduce)');
  let moving;
  function set(next, remember = true) {
    if (!reduce.matches) {
      root.dataset.railMoving = '';
      clearTimeout(moving);
      moving = setTimeout(() => delete root.dataset.railMoving, 260);
    }
    choice = next;
    try {
      if (next && remember) localStorage.setItem(key, next);
      else if (!next) localStorage.removeItem(key);
    } catch {}
    apply();
    hideTip();
  }

  // The label beside an icon: on hover after a moment, at once on keyboard
  // focus, and at once while moving from one icon to the next. Only while
  // collapsed, except for the control itself, which is an icon in both.
  let tip, tipFor = null, showing = false, wait;
  function hideTip() {
    clearTimeout(wait);
    if (tip) tip.hidden = true;
    tipFor = null;
  }
  function tipText(el) {
    if (el === toggle) {
      return `${el.querySelector('.rail-name').textContent}<kbd>[</kbd>`;
    }
    const name = el.querySelector('.rail-name')?.textContent || el.getAttribute('aria-label') || '';
    return name.replace(/[&<>"]/g, c => `&#${c.charCodeAt(0)};`);
  }
  function wants(el) {
    if (!el || root.classList.contains('tv') || innerWidth <= 680) return false;
    return collapsed() && Boolean(el.closest('.rail')) && (el === toggle || el.matches('a[href]'));
  }
  function showTip(el) {
    if (!tip) return;
    tip.innerHTML = tipText(el);
    const r = el.getBoundingClientRect(), rail = el.closest('.rail').getBoundingClientRect();
    tip.style.left = `${rail.right + 8}px`;
    tip.style.top = `${r.top + r.height / 2}px`;
    tip.hidden = false;
    tipFor = el;
    showing = true;
  }

  function keyed(e) {
    // AltGr types [ on many European layouts, and comes as Ctrl+Alt on Windows.
    const altGr = e.getModifierState?.('AltGraph') || (e.ctrlKey && e.altKey);
    if (e.key !== '[' || e.metaKey || (!altGr && (e.ctrlKey || e.altKey)) || e.defaultPrevented) return;
    if (e.target.closest?.('input,textarea,select,[contenteditable],dialog[open],[aria-modal="true"]')) return;
    if (/^#(play|live\/watch)\//.test(location.hash)) return;
    if (root.classList.contains('tv') || innerWidth <= 680) return;
    e.preventDefault();
    set(collapsed() ? 'expanded' : 'collapsed');
  }

  document.addEventListener('DOMContentLoaded', () => {
    toggle = document.querySelector('.rail-toggle');
    if (!toggle) return;
    tip = document.createElement('div');
    tip.className = 'rail-tip';
    tip.setAttribute('aria-hidden', 'true');
    tip.hidden = true;
    document.body.append(tip);
    apply();
    toggle.addEventListener('click', () => {
      set(collapsed() ? 'expanded' : 'collapsed');
      // A keyboard press keeps focus here; the label says what it does now.
      setTimeout(() => { if (toggle.matches(':focus-visible')) showTip(toggle); }, 260);
    });
    document.addEventListener('keydown', keyed);
    document.addEventListener('keydown', e => { if (e.key === 'Escape' && tipFor) hideTip(); });

    const rail = document.querySelector('.rail');
    rail.addEventListener('pointerover', e => {
      if (e.pointerType === 'touch') return;
      const el = e.target.closest('a[href], button');
      if (!wants(el)) { if (!el) hideTip(); return; }
      if (el === tipFor) return;
      clearTimeout(wait);
      if (showing) showTip(el); else wait = setTimeout(() => showTip(el), 350);
    });
    rail.addEventListener('pointerleave', () => { hideTip(); showing = false; });
    rail.addEventListener('focusin', e => {
      const el = e.target.closest('a[href], button');
      if (wants(el) && el.matches(':focus-visible')) showTip(el); else hideTip();
    });
    rail.addEventListener('focusout', e => { if (!rail.contains(e.relatedTarget)) { hideTip(); showing = false; } });
    addEventListener('scroll', hideTip, true);
    addEventListener('resize', hideTip);
    addEventListener('hashchange', hideTip);
  });

  // The mockup's panel: forget the choice, to see the sidebar follow the window.
  addEventListener('load', () => {
    if (typeof addMock !== 'function') return;
    const box = addMock('Sidebar', '<label><input type="checkbox"> Follows the window (no choice kept)</label>').querySelector('input');
    const show = () => { box.checked = !choice; };
    show();
    box.addEventListener('change', () => set(box.checked ? null : (collapsed() ? 'collapsed' : 'expanded')));
    toggle?.addEventListener('click', show);
    document.addEventListener('keydown', () => setTimeout(show));
  });

  window.boshRail = { set, get choice() { return choice; }, collapsed };
})();
