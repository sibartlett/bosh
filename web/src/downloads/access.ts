// Where downloads show (DESIGN.md#downloads): the Download control where
// the profile may download and the address is secure; the Downloads page,
// and its entry in the navigation, only where this device keeps them too.
import { useQuery } from "@tanstack/react-query";
import type { Me } from "../api";
import { meQuery } from "../signin/session";
import { useKeeps, type CantKeep } from "./device";

export interface Access {
  me: Me | undefined;
  /** Download shows: a secure address, and a profile whose limits allow it. */
  shows: boolean;
  /** This device keeps downloads; null while it's found out. */
  keeps: boolean | null;
  /** Why it doesn't, when it doesn't. */
  why: CantKeep | null;
  /** The Downloads page is there: Download shows and this device keeps them. */
  page: boolean;
  /** This device collects for whoever's signed in: it keeps them, whatever the profile may do now. */
  collects: boolean;
}

export function useAccess(): Access {
  // Only read: the pages ask who's signed in.
  const me = useQuery({ ...meQuery, enabled: false }).data;
  const { keeps, why } = useKeeps();
  const shows = !!globalThis.isSecureContext && me?.profile.downloads === true;
  return {
    me,
    shows,
    keeps,
    why,
    page: shows && keeps === true,
    collects: !!globalThis.isSecureContext && !!me && keeps === true,
  };
}
