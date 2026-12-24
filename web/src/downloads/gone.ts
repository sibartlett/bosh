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

/** Tells the server a download was removed, as the profile that removed it: whether it took it. */
function tell(id: string, by: string | null, leaving = false): Promise<boolean> {
  const request = new Request(new URL(`/api/v1/conversions/${encodeURIComponent(id)}`, location.origin), {
    method: "DELETE",
    credentials: "same-origin",
    headers: { "X-Requested-With": "web" },
    keepalive: leaving,
  });
  return begunFor(by, () => fetchApi(request)).then(
    (answer) => answer.ok,
    () => false,
  );
}

/** Carries out what was removed, as Downloads is left; true if there was any. `leaving`: the page is going, so it's sent to outlast it. */
export function carryOut(leaving: boolean): boolean {
  if (!goneNow.size) return false;
  for (const [id, by] of goneNow) void tell(id, by, leaving);
  setGoneNow(new Map());
  return true;
}

/** Removed no more: carried out, or put back on Undo. */
function settled(id: string) {
  const next = new Map(goneNow);
  if (next.delete(id)) setGoneNow(next);
}

/**
 * Before a switch of profile: what was removed is carried out as the one
 * before, waited for a moment. One the server didn't take keeps its Undo,
 * should the switch be refused.
 */
export async function settleRemovals(): Promise<void> {
  if (!goneNow.size) return;
  const told = [...goneNow].map(async ([id, by]) => {
    if (await tell(id, by)) settled(id);
  });
  await Promise.race([Promise.all(told), new Promise((done) => setTimeout(done, WITHIN_MS))]);
}

/** What's removed by download id, and how one is removed or, on Undo, put back. */
export function useGone(): [typeof goneNow, (id: string, on: boolean) => void] {
  const gone = useSyncExternalStore(watch, () => goneNow);
  return [
    gone,
    (id, on) => {
      if (on) setGoneNow(new Map(goneNow).set(id, profileNow()));
      else settled(id);
    },
  ];
}
