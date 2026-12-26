// The player's controls hide while it plays and nothing is touched
// (DESIGN.md#the-players-controls).
import { useEffect, useRef } from "react";
import type { Handle } from "./media";

/** The controls hide after this long playing with nothing touched. */
const HIDE_AFTER_MS = 3_000;

/**
 * Hides the controls (`setIdle`) while `handle` plays, unless something
 * open or in the way keeps them (`mayHide` false). `poke` shows them and
 * starts the wait again; pointing at them (`hovering`) or dragging the seek
 * bar (`dragging`) keeps them.
 */
export function useHiding(mayHide: boolean, handle: Handle | null, paused: boolean, setIdle: (idle: boolean) => void) {
  const hovering = useRef(false);
  const dragging = useRef(false);
  const hideTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const canHide = useRef(false);
  canHide.current = mayHide && !paused && !hovering.current && !dragging.current;
  const poke = () => {
    setIdle(false);
    clearTimeout(hideTimer.current);
    const wait = () => {
      hideTimer.current = setTimeout(() => {
        if (canHide.current) setIdle(true);
        else if (handle && !handle.video.paused) wait();
      }, HIDE_AFTER_MS);
    };
    wait();
  };
  useEffect(() => {
    if (!paused) poke();
    else setIdle(false);
  }, [paused]);
  useEffect(() => () => clearTimeout(hideTimer.current), []);
  return { hovering, dragging, poke };
}
