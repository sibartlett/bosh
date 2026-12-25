// Whose each player's address in this tab's history is
// (specs/web.md#two-tabs-one-session): a film's, a channel's or a kept
// download's opens for the profile it was opened for. Another's, come back
// to after a switch of profile or loaded again after one, goes Home. Kept
// by the entry's key, never by what it plays, so the same title opened
// afresh, by a link or a bookmark, is an address of its own.
import { useCallback, useContext, useEffect } from "react";
import { UNSAFE_NavigationContext, useLocation, useNavigate, type Location } from "react-router";

const KEPT = "bosh-players";
/** How many are remembered: further back than anyone goes. */
const MOST = 200;

/** The profile each address was opened for, by its entry's key, the newest last. */
let whose: Map<string, string> | null = null;

const isString = (value: unknown) => typeof value === "string";

function known(): Map<string, string> {
  if (whose) return whose;
  try {
    const kept: unknown = JSON.parse(sessionStorage.getItem(KEPT) ?? "[]");
    whose = new Map(
      Array.isArray(kept)
        ? kept.filter((one): one is [string, string] => Array.isArray(one) && one.length === 2 && one.every(isString))
        : [],
    );
  } catch {
    whose = new Map();
  }
  return whose;
}

/** The address at `key` is `profile`'s, unless it's someone's already. */
export function openedFor(key: string, profile: string) {
  const all = known();
  if (all.has(key)) return;
  all.set(key, profile);
  for (const old of [...all.keys()].slice(0, -MOST)) all.delete(old);
  try {
    sessionStorage.setItem(KEPT, JSON.stringify([...all]));
  } catch {
    // Not kept past a reload: known until then.
  }
}

/** Whether the address at `key` was opened for another profile than `profile`. */
export function isAnothers(key: string, profile: string): boolean {
  const by = known().get(key);
  return by !== undefined && by !== profile;
}

/** For tests: a tab just opened; `kept`, or the page just loaded again in it. */
export function forgetWhose(kept = false) {
  whose = null;
  if (!kept) sessionStorage.removeItem(KEPT);
}

/**
 * Asks the router's history where the page was sent last. `useLocation` is
 * the address drawn: the router draws one it's sent to when it can, and
 * another profile taken up meanwhile is drawn first. The router gives its
 * history no other way.
 */
export function useSentTo(): () => Pick<Location, "key" | "pathname"> {
  const { basename, navigator } = useContext(UNSAFE_NavigationContext);
  return useCallback(() => {
    const { key, pathname } = (navigator as unknown as { location: Location }).location;
    return { key, pathname: pathname.slice(basename.replace(/\/$/, "").length) };
  }, [basename, navigator]);
}

/** Goes Home from the player's address drawn, in its place: with nothing playing, it's blank. Not once the page was sent on. */
export function useHomeInstead(): () => void {
  const { key } = useLocation();
  const sentTo = useSentTo();
  const navigate = useNavigate();
  return () => {
    if (sentTo().key === key) void navigate("/", { replace: true });
  };
}

/** Whether the player's address drawn for `profile` is theirs to have drawn: another's goes Home. */
export function useTheirs(profile: string): boolean {
  const { key } = useLocation();
  const home = useHomeInstead();
  const theirs = !isAnothers(key, profile);
  useEffect(() => {
    if (theirs) openedFor(key, profile);
    else home();
  }, [key, profile, theirs]);
  return theirs;
}
