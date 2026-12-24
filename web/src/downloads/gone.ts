// What was removed on Downloads' Other devices, Undo still offered
// (specs/web.md#offline-downloads): carried out on leaving Downloads, or
// before a switch of profile here, each as the profile that removed it.
import { useSyncExternalStore } from "react";
import { fetchApi } from "../api";
import { begunFor, profileNow } from "../askedAs";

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

/** How long a switch of profile waits for the server to hear of them. */
const WITHIN_MS = 3000;

/** Carries out what was removed; null if nothing was. `leaving`: the page is going, so it's sent to outlast it. */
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

/** Before a switch of profile: what was removed is carried out as the one before, waited for a moment. */
export async function settleRemovals(): Promise<void> {
  const told = carryOut(false);
  if (told) await Promise.race([told, new Promise((done) => setTimeout(done, WITHIN_MS))]);
}

/** What's removed by download id, and how one is removed or, on Undo, put back. */
export function useGone(): [typeof goneNow, (id: string, on: boolean) => void] {
  const gone = useSyncExternalStore(watch, () => goneNow);
  return [
    gone,
    (id, on) => {
      const next = new Map(goneNow);
      if (on) next.set(id, profileNow());
      else next.delete(id);
      setGoneNow(next);
    },
  ];
}
