import { useCallback } from "react";

/**
 * Keeps the chosen tab in view in a row of tabs that scrolls: a ref for the
 * row. It's brought to the middle when the row is drawn or another is chosen,
 * and again as the tabs change (a font, a count or a request's words
 * arriving), until the person scrolls the row or moves focus to another of its
 * tabs: then it's left alone until another is chosen or the window changes
 * width, as when a phone is turned. The chosen tab is kept in view while a
 * remote or the keyboard is on it. Only the row moves, never the page, and at
 * once.
 */
export function useActiveTab() {
  // A callback ref also handles strips mounted after the results arrive.
  return useCallback((strip: HTMLElement | null) => {
    if (!strip) return;
    // The tab last brought into view, where that left the row, and how wide the window was.
    let shown: Element | null = null;
    let left = 0;
    let width = 0;
    // Whether the person has scrolled the row since, or focus has been on another of its tabs.
    let touched = false;
    const onAnother = (focused: Element | null) =>
      focused !== strip && strip.contains(focused) && !shown?.contains(focused);
    const moved = () => {
      const now = Math.abs(strip.scrollLeft);
      // A row whose tabs shrank is pulled back to its new end: nobody scrolled it.
      const pulled = now < Math.abs(left) && now >= strip.scrollWidth - strip.clientWidth - 1;
      return !pulled && Math.abs(strip.scrollLeft - left) > 1;
    };
    const focused = (event: FocusEvent) => {
      touched ||= onAnother(event.target as Element);
    };
    const scrolled = () => {
      touched ||= moved();
    };
    const reveal = () => {
      const active = strip.querySelector('[aria-current], [aria-selected="true"]');
      if (!active) return;
      // The row's own width won't do for the window's: a row that fits grows with its tabs.
      const same = active === shown && window.innerWidth === width;
      if (same && (touched || moved()) && !active.matches(":focus-visible")) return;
      if (strip.scrollWidth > strip.clientWidth) {
        const box = strip.getBoundingClientRect();
        const tab = active.getBoundingClientRect();
        strip.scrollLeft += (tab.left + tab.right - box.left - box.right) / 2;
      }
      shown = active;
      left = strip.scrollLeft;
      width = window.innerWidth;
      touched = onAnother(document.activeElement);
    };
    reveal();
    strip.addEventListener("focusin", focused);
    strip.addEventListener("scroll", scrolled);
    // A late category can move the active link without resizing it.
    const sizes = typeof ResizeObserver !== "undefined" ? new ResizeObserver(reveal) : null;
    const observeLinks = () => {
      sizes?.disconnect();
      sizes?.observe(strip);
      for (const link of strip.children) sizes?.observe(link);
    };
    observeLinks();
    const categories = new MutationObserver((changes) => {
      if (changes.some((change) => change.target === strip)) observeLinks();
      reveal();
    });
    categories.observe(strip, {
      childList: true,
      subtree: true,
      attributeFilter: ["aria-current", "aria-selected"],
    });
    return () => {
      strip.removeEventListener("focusin", focused);
      strip.removeEventListener("scroll", scrolled);
      categories.disconnect();
      sizes?.disconnect();
    };
  }, []);
}
