// The player's controls hide while it plays and nothing is touched
// (DESIGN.md#the-players-controls).
import { useEffect, useRef } from "react";

/** The controls hide after this long playing with nothing touched. */
const HIDE_AFTER_MS = 3_000;

/**
 * Hides the controls (`setIdle`) while it plays, unless something open or
 * in the way keeps them (`mayHide` false). `poke` shows them and starts the
 * wait again, as playing on does, and whatever kept them going away; pointing
 * at them (`hovering`) or dragging the seek bar (`dragging`) keeps them.
 */
export function useHiding(mayHide: boolean, paused: boolean, setIdle: (idle: boolean) => void) {
  const hovering = useRef(false);
  const dragging = useRef(false);
  const hideTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  // Read as the wait ends, not as it began: another stream may play by then.
  const canHide = useRef(false);
  canHide.current = mayHide && !paused;
  const poke = () => {
    setIdle(false);
    clearTimeout(hideTimer.current);
    const wait = () => {
      hideTimer.current = setTimeout(() => {
        if (!canHide.current) return;
        if (hovering.current || dragging.current) wait();
        else setIdle(true);
      }, HIDE_AFTER_MS);
    };
    wait();
  };
  useEffect(() => {
    if (paused) setIdle(false);
    else poke();
  }, [paused, mayHide]);
  useEffect(() => () => clearTimeout(hideTimer.current), []);
  return { hovering, dragging, poke };
}
