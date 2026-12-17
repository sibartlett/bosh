// Whether a clamped block of text (a story, a biography) holds more than it
// shows, so a More can open it.
import { useLayoutEffect, useState, type RefObject } from "react";

/**
 * Whether `ref`'s text overflows its clamp while `open` is false; checked
 * again once the fonts are in, as its width changes, and when `text` does.
 */
export function useClamped(ref: RefObject<HTMLElement | null>, open: boolean, text: string): boolean {
  const [clamped, setClamped] = useState(false);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element || open) return;
    const fits = () => setClamped(element.scrollHeight > element.clientHeight + 2);
    fits();
    void document.fonts?.ready.then(fits);
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(fits);
    watch.observe(element);
    return () => watch.disconnect();
  }, [ref, open, text]);
  return clamped;
}
