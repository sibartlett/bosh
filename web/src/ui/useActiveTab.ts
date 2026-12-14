import { useLayoutEffect, useRef } from "react";
import { useLocation } from "react-router";

export function useActiveTab() {
  const tabs = useRef<HTMLElement>(null);
  const { pathname } = useLocation();
  // On narrow screens and after a font change, reveal the selected link
  // without scrolling the page itself.
  useLayoutEffect(() => {
    const strip = tabs.current;
    const active = strip?.querySelector("[aria-current]");
    if (!strip || !active) return;
    const reveal = () => {
      if (strip.scrollWidth <= strip.clientWidth) return;
      const box = strip.getBoundingClientRect();
      const link = active.getBoundingClientRect();
      strip.scrollLeft += (link.left + link.right - box.left - box.right) / 2;
    };
    reveal();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(reveal);
    observer.observe(strip);
    for (const link of strip.children) observer.observe(link);
    return () => observer.disconnect();
  }, [pathname]);
  return tabs;
}
