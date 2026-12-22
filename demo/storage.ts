let resetting = false;

/** Keeps `text` in this browser under `name`; whether it could. Nothing is kept once a reset has begun. */
export function keep(name: string, text: string): boolean {
  if (resetting) return false;
  try {
    localStorage.setItem(name, text);
    return true;
  } catch {
    // Storage is off or full: changes still apply to this visit.
    return false;
  }
}

/** Refuses saves from here until the page reloads, so one still under way can't undo a reset. */
export function stopKeeping() {
  resetting = true;
}
