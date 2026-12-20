// Where downloads show (DESIGN.md#downloads): the Download control and the
// Downloads page where the profile may download, the page there too where
// this device can't keep downloads (it follows the other devices'; at a
// plain `http://` address, it links to Bosh's); collecting wherever this
// device keeps them.
import { useQuery } from "@tanstack/react-query";
import type { Me } from "../api";
import { deviceId } from "../profile";
import { meQuery, picksQuery } from "../signin/session";
import { useKeeps, type CantKeep } from "./device";
import { useHereOf } from "./collector";
import { devicesQuery } from "./data";
import { keptOf } from "./kept";

export interface Access {
  me: Me | undefined;
  /** Download shows, and the Downloads page: a profile whose limits allow downloads. */
  shows: boolean;
  /** This device keeps downloads; null while it's found out. */
  keeps: boolean | null;
  /** Why it doesn't, when it doesn't. */
  why: CantKeep | null;
  /** The profile may download to this device (its limits' devices): known once the server lists it. */
  mayHere: boolean;
  /** This device keeps this profile's downloads: it can, and the profile may download here. */
  here: boolean;
  /** The Downloads page is there: wherever Download shows. */
  page: boolean;
}

export function useAccess(): Access {
  // Only read: the pages ask who's signed in.
  const me = useQuery({ ...meQuery, enabled: false }).data;
  const { keeps, why } = useKeeps();
  // At a plain `http://` address too: downloads to other devices are sent from there, and the menu links to Bosh's address.
  const shows = me?.profile.downloads === true;
  // Only read too: the control and the page ask for the devices.
  const devices = useQuery({ ...devicesQuery, enabled: false }).data;
  const self = devices?.devices.find((d) => d.id === deviceId());
  // Not listed (it says what it is as Bosh opens, and Safari outside the Home Screen app isn't
  // one that keeps downloads): allowed where the profile downloads on any device; where it chose
  // devices, a new one isn't among them.
  const mayHere = self ? self.may_download : (devices?.any_device ?? true);
  return { me, shows, keeps, why, mayHere, here: keeps === true && mayHere, page: shows };
}

/**
 * Whether this device collects for the profile (the shell's alone): where
 * it keeps downloads and the profile downloads, as it collects every
 * profile's of the account for it, or where it keeps downloads of the
 * profile's from before, though it may no longer download, so its
 * check-in removes them.
 */
export function useCollects(access: Access): boolean {
  const profile = access.me?.profile.id;
  // Only whether the profile's read and has some, so a chunk coming in draws nothing here.
  const read = useHereOf((here) => (here.read && here.profile === profile ? here.kept.length > 0 : null));
  const keptHere = useQuery({
    queryKey: ["downloads", "kept-here", profile],
    queryFn: () => keptOf(profile!).then((kept) => kept.length > 0),
    enabled: !!globalThis.isSecureContext && !!profile && access.keeps === true && !access.shows,
    staleTime: Infinity,
  }).data;
  if (access.keeps !== true) return false;
  if (access.shows) return true;
  // Once collecting, what it read says, so it stops once the last is removed.
  return read ?? keptHere === true;
}

/**
 * The account's main profile's name, who chooses where its other profiles
 * download; null for the main profile itself, and until it's known.
 */
export function useMainName(): string | null {
  const me = useQuery({ ...meQuery, enabled: false }).data;
  const other = !!me && !me.profile.main;
  const picks = useQuery({ ...picksQuery, enabled: other }).data;
  // Until the profiles are read (or offline), unknown: the words that don't name it.
  return other ? (picks?.find((p) => p.main)?.name ?? null) : null;
}
