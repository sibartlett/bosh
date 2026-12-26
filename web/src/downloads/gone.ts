// What was removed on Downloads' Other devices, Undo still offered
// (specs/web.md#offline-downloads): carried out on leaving Downloads, each as
// the profile that removed it. A switch of profile made here carries out
// that profile's with it (signin/session.ts); one made in another tab drops
// them, as they can't be sent as that profile any more.
import { useSyncExternalStore } from "react";
import { api, call, fetchApi, refusedWith } from "../api";
import { begunFor, isSwitching, movedOnFrom, onSwitching, profileNow } from "../askedAs";
import { t } from "../i18n";
import { announce } from "../ui";

/** A download on its way: its title and its device's name, as they're said. */
export interface Coming {
  title: string;
  device: string;
}

export interface Gone {
  /** The profile that removed it. */
  by: string | null;
  /** For one canceled on its way, which stays if it arrives first: what's said of it then. Null for one removed. */
  comingTo: Coming | null;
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

/** What's said where nothing of a season's on its way to `device` was canceled: it had all arrived, failed or gone. */
export const noneComing = (device: string) => t("downloads:said.canceledNone", { device });

/** What's said where one title canceled on its way had arrived. */
export const alreadyThere = (coming: Coming) => t("downloads:said.alreadyThere", { ...coming });

/** What's said once one title on its way was asked to be canceled, as `cancelOneComing` answers. */
export const canceledWords = (canceled: boolean | "arrived", coming: Coming) => {
  if (canceled === "arrived") return alreadyThere(coming);
  return canceled
    ? t("downloads:said.canceled", { title: coming.title })
    : t("downloads:said.notComing", { ...coming });
};

/** Whether a download is on its device, as the server lists it: one it won't cancel may have failed instead. False where it can't be told. */
export const hasArrived = (id: string): Promise<boolean> =>
  call(api.GET("/api/v1/conversions")).then(
    ({ downloads, others }) =>
      [...downloads, ...others.map((o) => o.download)].some((d) => d.id === id && d.state === "on_device"),
    () => false,
  );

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
    // It got there first, or failed, and stays. A switch of profile refuses with a 409 of its own.
    if (comingTo === null || !answer || !(await refusedWith(answer, 409, "conflict")) || movedOnFrom(by)) return;
    const arrived = await begunFor(by, () => hasArrived(id));
    if (!movedOnFrom(by)) announce(canceledWords(arrived && "arrived", comingTo));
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
export function useGone(): [typeof goneNow, (id: string, on: boolean, comingTo?: Coming | null) => void, boolean] {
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
