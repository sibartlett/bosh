// What was removed on Downloads' Other devices, Undo still offered
// (specs/web.md#offline-downloads): carried out on leaving Downloads, each as
// the profile that removed it. A switch of profile made here carries out
// that profile's with it (signin/session.ts); one made in another tab drops
// them, as they can't be sent as that profile any more.
import { useSyncExternalStore } from "react";
import { fetchApi } from "../api";
import { begunFor, isSwitching, movedOnFrom, onSwitching, profileNow } from "../askedAs";
import { t } from "../i18n";
import { announce } from "../ui";

interface Gone {
  /** The profile that removed it. */
  by: string | null;
  /** Its device's name, for one canceled on its way there: it stays if it arrives first. Null for one removed. */
  comingTo: string | null;
}

/** Each download removed. A new map on each change. */
let goneNow: ReadonlyMap<string, Gone> = new Map();
const watchers = new Set<() => void>();
const setGoneNow = (next: typeof goneNow) => {
  goneNow = next;
  watchers.forEach((changed) => changed());
};
const watch = (changed: () => void) => {
  watchers.add(changed);
  return () => void watchers.delete(changed);
};

/** Said once one canceled on its way to `device` has arrived there, and so stays. */
export const sayArrived = (device: string) => announce(t("downloads:said.canceledNone", { device }));

/**
 * Carries out what was removed, Undo no longer offered, each as the profile
 * that removed it; null if nothing was. `leaving`: the page is going, so
 * it's sent to outlast it.
 */
export function carryOut(leaving: boolean): Promise<unknown> | null {
  if (!goneNow.size) return null;
  const told = [...goneNow].map(async ([id, { by, comingTo }]) => {
    const url = new URL(`/api/v1/conversions/${encodeURIComponent(id)}`, location.origin);
    if (comingTo !== null) url.searchParams.set("coming", "true");
    const request = new Request(url, {
      method: "DELETE",
      credentials: "same-origin",
      headers: { "X-Requested-With": "web" },
      keepalive: leaving,
    });
    const answer = await begunFor(by, () => fetchApi(request)).catch(() => undefined);
    // Of the refusals, a switch of profile's has a code of its own.
    if (comingTo === null || answer?.status !== 409 || movedOnFrom(by)) return;
    const { code } = (await answer.json().catch(() => ({}))) as { code?: string };
    if (code === "conflict") sayArrived(comingTo);
  });
  setGoneNow(new Map());
  return Promise.all(told);
}

/** What `profile` removed, and what it canceled on its way, for its switch to another to carry out. */
export function goneOf(profile: string | null): { removed: string[]; canceled: string[] } {
  const theirs = [...goneNow].filter(([, { by }]) => by === profile);
  const ids = (coming: boolean) => theirs.flatMap(([id, { comingTo }]) => ((comingTo !== null) === coming ? [id] : []));
  return { removed: ids(false), canceled: ids(true) };
}

/** Another profile has the page: nothing is removed any more, nor Undo offered. Whether anything was. */
export function forgetGone(): boolean {
  if (!goneNow.size) return false;
  setGoneNow(new Map());
  return true;
}

/**
 * What's removed by download id; how one is removed (`comingTo`, as
 * `Gone` has it) or, on Undo, put back; and whether neither can be now (`fixed`). While a switch made here is asked
 * for, the server has been told what to remove and may have the next profile
 * already, so nothing's removed or put back until it's answered.
 */
export function useGone(): [typeof goneNow, (id: string, on: boolean, comingTo?: string | null) => void, boolean] {
  const gone = useSyncExternalStore(watch, () => goneNow);
  const fixed = useSyncExternalStore(onSwitching, isSwitching);
  return [
    gone,
    (id, on, comingTo = null) => {
      const next = new Map(goneNow);
      if (on) next.set(id, { by: profileNow(), comingTo });
      else next.delete(id);
      setGoneNow(next);
    },
    fixed,
  ];
}
