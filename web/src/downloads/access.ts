// Where downloads show (DESIGN.md#downloads): the Download control where
// the profile may download and the address is secure; the Downloads page,
// and its entry in the navigation, only where this device keeps them too.
import { useQuery } from "@tanstack/react-query";
import type { Me } from "../api";
import { meQuery } from "../signin/session";
import { useKeeps, type CantKeep } from "./device";
import { useHereOf } from "./collector";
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
}

export function useAccess(): Access {
  // Only read: the pages ask who's signed in.
  const me = useQuery({ ...meQuery, enabled: false }).data;
  const { keeps, why } = useKeeps();
  const shows = !!globalThis.isSecureContext && me?.profile.downloads === true;
  return { me, shows, keeps, why, page: shows && keeps === true };
}

/**
 * Whether this device collects for the profile (the shell's alone): where
 * the page is there, or where it keeps downloads of the profile's from
 * before, though it may no longer download, so its check-in removes them.
 */
export function useCollects(access: Access): boolean {
  const profile = access.me?.profile.id;
  // Only whether the profile's read and has some, so a chunk coming in draws nothing here.
  const read = useHereOf((here) => (here.read && here.profile === profile ? here.kept.length > 0 : null));
  const keptHere = useQuery({
    queryKey: ["downloads", "kept-here", profile],
    queryFn: () => keptOf(profile!).then((kept) => kept.length > 0),
    enabled: !!globalThis.isSecureContext && !!profile && access.keeps === true && !access.page,
    staleTime: Infinity,
  }).data;
  if (access.page) return true;
  if (access.keeps !== true) return false;
  // Once collecting, what it read says, so it stops once the last is removed.
  return read ?? keptHere === true;
}
