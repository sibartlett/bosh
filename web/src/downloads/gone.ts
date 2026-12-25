// What was removed on Downloads' Other devices, Undo still offered
// (specs/web.md#offline-downloads): carried out on leaving Downloads, each as
// the profile that removed it. A switch of profile made here carries out
// that profile's with it (signin/session.ts); one made in another tab drops
// them, as they can't be sent as that profile any more.
import { useSyncExternalStore } from "react";
import { fetchApi } from "../api";
import { begunFor, isSwitching, onSwitching, profileNow } from "../askedAs";

/** Each download removed, and by which profile. A new map on each change. */
let goneNow: ReadonlyMap<string, string | null> = new Map();
const watchers = new Set<() => void>();
const setGoneNow = (next: typeof goneNow) => {
  goneNow = next;
  watchers.forEach((changed) => changed());
};
const watch = (changed: () => void) => {
  watchers.add(changed);
  return () => void watchers.delete(changed);
};

/**
 * Carries out what was removed, Undo no longer offered, each as the profile
 * that removed it; null if nothing was. `leaving`: the page is going, so
 * it's sent to outlast it.
 */
export function carryOut(leaving: boolean): Promise<unknown> | null {
  if (!goneNow.size) return null;
  const told = [...goneNow].map(([id, by]) => {
    const request = new Request(new URL(`/api/v1/conversions/${encodeURIComponent(id)}`, location.origin), {
      method: "DELETE",
      credentials: "same-origin",
      headers: { "X-Requested-With": "web" },
      keepalive: leaving,
    });
    return begunFor(by, () => fetchApi(request)).catch(() => undefined);
  });
  setGoneNow(new Map());
  return Promise.all(told);
}

/** What `profile` removed, for its switch to another to carry out. */
export function goneOf(profile: string | null): string[] {
  return [...goneNow].flatMap(([id, by]) => (by === profile ? [id] : []));
}

/** Another profile has the page: nothing is removed any more, nor Undo offered. Whether anything was. */
export function forgetGone(): boolean {
  if (!goneNow.size) return false;
  setGoneNow(new Map());
  return true;
}

/**
 * What's removed by download id; how one is removed or, on Undo, put back,
 * and whether it was; and whether neither can be now. While a switch made
 * here is asked for, the server has been told what to remove and may have
 * the next profile already, so nothing's removed or put back until it's
 * answered.
 */
export function useGone(): [typeof goneNow, (id: string, on: boolean) => boolean, boolean] {
  const gone = useSyncExternalStore(watch, () => goneNow);
  const fixed = useSyncExternalStore(onSwitching, isSwitching);
  return [
    gone,
    (id, on) => {
      if (isSwitching()) return false;
      const next = new Map(goneNow);
      if (on) next.set(id, profileNow());
      else next.delete(id);
      setGoneNow(next);
      return true;
    },
    fixed,
  ];
}
