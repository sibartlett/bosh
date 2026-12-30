// Watch while Play goes to a target that takes no channel: the account's own
// players, and the apps (specs/casting.md#live-tv). It plays here, and the
// player says why, once for each time Play is sent there while the page is open.
import { selectionName } from "../remote/groups";
import { currentRemote, playsOn } from "../remote/socket";
import { castsChannels } from "./cast";

/** A target Play goes to that takes no channel: its name, and the choice that sent Play there. */
export interface NotSent {
  name: string;
  chosen: object | number | null;
}

/** Why a channel plays here: asked for here (Watch here), or kept from where Play goes; null, Play goes here. */
export type WhyHere = "asked" | NotSent | null;

/** Where Play goes, if a channel can't be sent there; else null. */
export function notSentTo(): NotSent | null {
  const remote = currentRemote();
  if (remote.group) return { name: selectionName(remote.group), chosen: remote.groupPick! };
  const on = playsOn(remote);
  return on && !castsChannels(on) ? { name: on.name, chosen: remote.chosen } : null;
}

/** The choice of where Play goes that it was said for last. */
let saidFor: object | number | null = null;

/** Whether that's to be said: Play still goes there, and it wasn't said of this choice. Asked once, as it's said. */
export function takeUnsaid({ chosen }: NotSent): boolean {
  if (chosen === saidFor || chosen !== notSentTo()?.chosen) return false;
  saidFor = chosen;
  return true;
}
