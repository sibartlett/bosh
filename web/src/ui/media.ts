// What the screen and the person's settings say, by CSS media queries
// (DESIGN.md#breakpoints, DESIGN.md#motion).
import { useCallback, useSyncExternalStore } from "react";

/** Whether `query` matches now; false where the browser can't ask. */
export function matches(query: string): boolean {
  return globalThis.matchMedia?.(query).matches ?? false;
}

/** Whether `query` matches, drawn again when that changes. */
export function useMediaQuery(query: string): boolean {
  const subscribe = useCallback(
    (changed: () => void) => {
      const list = globalThis.matchMedia?.(query);
      list?.addEventListener("change", changed);
      return () => list?.removeEventListener("change", changed);
    },
    [query],
  );
  return useSyncExternalStore(subscribe, () => matches(query));
}

/** A phone's width (DESIGN.md#breakpoints). */
export const PHONE = "(max-width: 680px)";

/** Whether to keep still: reduced motion asked for, or a browser that can't say, taken as asking. */
export function prefersStill(): boolean {
  return globalThis.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? true;
}
