import { useCallback } from "react";
import { useLocation } from "react-router";

export function useActiveTab() {
  const { pathname, search } = useLocation();
  // On narrow screens and after a font change, reveal the selected link
  // without scrolling the page itself.
  // A callback ref also handles strips mounted after the results arrive.
  return useCallback(
    (strip: HTMLElement | null) => {
      if (!strip) return;
      const reveal = () => {
        const active = strip.querySelector("[aria-current]");
        if (!active || strip.scrollWidth <= strip.clientWidth) return;
        const box = strip.getBoundingClientRect();
        const link = active.getBoundingClientRect();
        strip.scrollLeft += (link.left + link.right - box.left - box.right) / 2;
      };
      reveal();
      // A late category can move the active link without resizing it.
      const sizes = typeof ResizeObserver !== "undefined" ? new ResizeObserver(reveal) : null;
      const observeLinks = () => {
        sizes?.disconnect();
        sizes?.observe(strip);
        for (const link of strip.children) sizes?.observe(link);
      };
      observeLinks();
      const categories = new MutationObserver(() => {
        observeLinks();
        reveal();
      });
      categories.observe(strip, { childList: true });
      return () => {
        categories.disconnect();
        sizes?.disconnect();
      };
    },
    [pathname, search],
  );
}
