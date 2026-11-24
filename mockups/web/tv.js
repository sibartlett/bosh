// TV browsers (Samsung's and LG's): a layout that fits the screen and works
// with the remote's arrows (specs/web.md → Browsers and devices). Loaded in
// the <head> of both pages, so the layout is right before the page draws.
// On: a TV's browser, or the mockup's "TV browser" switch (or ?tv in the
// address). Styles are tv.css.
(() => {
  let on = /SMART-TV|Tizen|Web0S|webOS|NetCast|HbbTV/i.test(navigator.userAgent);
  try { const saved = sessionStorage.getItem('bosh-tv'); if (saved !== null) on = saved === '1'; } catch {}
  if (new URLSearchParams(location.search).has('tv')) on = true;
  document.documentElement.classList.toggle('tv', on);
  window.boshTV = {
    on,
    set(value) { try { sessionStorage.setItem('bosh-tv', value ? '1' : '0'); } catch {} location.reload(); },
  };
  if (!on) return;

  const focusable = 'a[href], button:not([disabled]), input:not([type=hidden]):not([disabled]), select, textarea, summary, [tabindex]:not([tabindex="-1"])';
  const reduce = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

  function shown(el) {
    const r = el.getBoundingClientRect();
    if (!r.width || !r.height) return false;
    if (el.closest('[hidden], [inert], [aria-hidden="true"]')) return false;
    return getComputedStyle(el).visibility !== 'hidden';
  }
  // Where the arrows can go: the open menu or dialog, else the page (not the mockup panel).
  function scope() {
    const open = [...document.querySelectorAll('dialog[open], [popover]:popover-open')].pop();
    return open || document;
  }
  function candidates(from) {
    const inMock = from?.closest?.('details.mock');
    return [...scope().querySelectorAll(focusable)].filter(el => el !== from && shown(el) && (inMock ? el.closest('details.mock') : !el.closest('details.mock')));
  }
  // The rail and the toolbar stay put while the page scrolls under them, so
  // Up and Down keep to the part focus is in: the rail is reached with Left,
  // the toolbar with Up from the top of the page.
  const part = el => el.closest('.rail') ? 'rail' : el.closest('.toolbar') ? 'bar' : 'page';
  function reachable(from, key, all) {
    if (key === 'ArrowLeft' || key === 'ArrowRight') return all;
    const here = part(from);
    if (here === 'rail') return all.filter(el => part(el) === 'rail');
    if (here === 'bar') return key === 'ArrowUp' ? [] : all.filter(el => part(el) === 'page');
    const page = all.filter(el => part(el) === 'page');
    return key === 'ArrowUp' ? [page, all.filter(el => part(el) === 'bar')] : page;
  }
  // The nearest target in the direction, preferring ones in line with where focus is.
  function nearest(from, key) {
    const sets = reachable(from, key, candidates(from));
    for (const set of Array.isArray(sets[0]) ? sets : [sets]) {
      const found = closest(from, key, set);
      if (found) return found;
    }
    return null;
  }
  function closest(from, key, set) {
    const c = from.getBoundingClientRect();
    const cx = c.left + c.width / 2, cy = c.top + c.height / 2;
    // Down from a button set in a card's corner goes back to its card.
    if (key === 'ArrowDown') {
      const card = set.find(el => { const r = el.getBoundingClientRect(); return r.top <= c.top && r.left <= c.left && r.right >= c.right && r.bottom >= c.bottom; });
      if (card) return card;
    }
    let best = null, bestScore = Infinity;
    for (const el of set) {
      const r = el.getBoundingClientRect();
      const rx = r.left + r.width / 2, ry = r.top + r.height / 2;
      // Across, a target must lie wholly past focus. Up and down, its middle
      // need only be past focus's middle, so a button set in a card's corner
      // (Remove from Continue Watching) can be reached with Up.
      let primary, offset, overlap;
      if (key === 'ArrowRight') { if (r.left < c.right - 4) continue; primary = r.left - c.right; offset = Math.abs(ry - cy); overlap = Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top); }
      else if (key === 'ArrowLeft') { if (r.right > c.left + 4) continue; primary = c.left - r.right; offset = Math.abs(ry - cy); overlap = Math.min(r.bottom, c.bottom) - Math.max(r.top, c.top); }
      else if (key === 'ArrowDown') { if (ry <= cy + 4 || r.top <= c.top + 4) continue; primary = r.top - c.bottom; offset = Math.abs(rx - cx); overlap = Math.min(r.right, c.right) - Math.max(r.left, c.left); }
      else { if (ry >= cy - 4 || r.bottom >= c.bottom - 4) continue; primary = c.top - r.bottom; offset = Math.abs(rx - cx); overlap = Math.min(r.right, c.right) - Math.max(r.left, c.left); }
      const score = Math.max(0, primary) + (overlap > 0 ? 0 : offset * 2);
      if (score < bestScore) { bestScore = score; best = el; }
    }
    return best;
  }
  function move(el, key) {
    el.focus({ preventScroll: true });
    const vertical = key === 'ArrowUp' || key === 'ArrowDown';
    el.scrollIntoView({ block: vertical ? 'center' : 'nearest', inline: 'nearest', behavior: reduce() ? 'auto' : 'smooth' });
  }
  // Keys a control keeps for itself.
  function owns(el, key) {
    if (!el || el === document.body) return false;
    const across = key === 'ArrowLeft' || key === 'ArrowRight';
    if (el.matches('textarea')) return true;
    // Choices in a row (radios, sliders) take Left and Right; Up and Down leave
    // them. A closed select takes none: OK opens it.
    if (el.matches('[role=slider], input[type=range], input[type=radio]')) return across;
    // A text field moves its caret, until the caret reaches the end it's moving to.
    if (el.matches('input:not([type=checkbox]):not([type=button]):not([type=submit])') && across) {
      try { return key === 'ArrowLeft' ? el.selectionStart > 0 : el.selectionEnd < el.value.length; } catch { return true; }
    }
    if (el.closest('[role=tablist], [role=radiogroup]') && across) return true;
    return false;
  }
  const backKeys = new Set(['GoBack', 'BrowserBack']);
  document.addEventListener('keydown', e => {
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    const here = document.activeElement;
    const back = backKeys.has(e.key) || e.keyCode === 10009 || e.keyCode === 461;
    // The player has its own keys (seek, volume) while it's full screen, and
    // Back there does what Escape does: closes a panel, then leaves.
    if (document.querySelector('section.player:not([hidden]):not(.mini)')) {
      if (back) { e.preventDefault(); (here || document.body).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); }
      return;
    }
    if (back) {
      e.preventDefault();
      const open = [...document.querySelectorAll('[popover]:popover-open')].pop();
      const dialog = [...document.querySelectorAll('dialog[open]')].pop();
      if (open) open.hidePopover(); else if (dialog) dialog.close(); else history.back();
      return;
    }
    if (!['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(e.key) || owns(here, e.key)) return;
    const from = here && here !== document.body && !here.matches('main') ? here : null;
    const next = from ? nearest(from, e.key) : candidates(null).find(el => el.closest('main'));
    if (!next) return;
    e.preventDefault();
    move(next, e.key);
  });
  // A page opens with focus on its first action, so the remote has somewhere to start.
  const start = () => setTimeout(() => {
    const here = document.activeElement;
    if (here && here !== document.body && !here.matches('main') && shown(here)) return;
    const first = document.querySelector('main .action, main .profile-choice') || candidates(null).find(el => el.closest('main'));
    first?.focus({ preventScroll: true });
  }, 60);
  addEventListener('hashchange', start);
  addEventListener('load', start);
})();
