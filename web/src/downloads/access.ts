// Where downloads show (DESIGN.md#downloads): the Download control where
// the profile may download and the address is secure; the Downloads page,
// and its entry in the navigation, only where this device keeps them too.
import { useQuery } from "@tanstack/react-query";
import type { Me } from "../api";
import { meQuery } from "../signin/session";
import { useKeeps, type CantKeep } from "./device";
import { keptOf } from "./kept";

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
  /** This device collects: the page is there, or it keeps downloads of the profile's from before. */
  collects: boolean;
}

export function useAccess(): Access {
  // Only read: the pages ask who's signed in.
  const me = useQuery({ ...meQuery, enabled: false }).data;
  const { keeps, why } = useKeeps();
  const shows = !!globalThis.isSecureContext && me?.profile.downloads === true;
  const page = shows && keeps === true;
  // Kept here for a profile that may no longer download: still collected, so its check-in removes them.
  const keptHere = useQuery({
    queryKey: ["downloads", "kept-here", me?.profile.id],
    queryFn: () => keptOf(me!.profile.id).then((kept) => kept.length > 0),
    enabled: !!globalThis.isSecureContext && !!me && keeps === true && !page,
  }).data;
  return { me, shows, keeps, why, page, collects: page || (keeps === true && keptHere === true) };
}
