// A wait the server set (a lockout, a rest between tries) that ends on its
// own: the page lets go of it when its time comes.
import { useEffect, useEffectEvent } from "react";

/** The longest a timer waits (about 24 days): a longer one would end at once. */
const LONGEST_WAIT = 2 ** 31 - 1;

/**
 * Calls `onEnd` when `until` (milliseconds since the epoch) comes; nothing
 * while it's null. A wait longer than a timer takes stays until the page
 * is opened again, rather than ending early.
 */
export function useUntil(until: number | null, onEnd: () => void): void {
  const end = useEffectEvent(onEnd);
  useEffect(() => {
    if (until === null) return;
    const left = until - Date.now();
    if (left > LONGEST_WAIT) return;
    const wait = setTimeout(end, Math.max(0, left));
    return () => clearTimeout(wait);
  }, [until]);
}
