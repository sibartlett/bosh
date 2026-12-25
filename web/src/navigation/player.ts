import { modalOpen } from "../ui/modal";
import { controlDirection } from "./controls";
import { across } from "./direction";

export type PlayerButton = "y" | "lb" | "rb" | "lt" | "rt";

// The player's keys (player/keys.ts) the shoulders, triggers and Y stand
// for; in the live player, the triggers change channel (live/player).
const PLAYER: Partial<Record<PlayerButton, string>> = { lb: "j", rb: "l", lt: "N", rt: "n", y: "s" };
const LIVE: Partial<Record<PlayerButton, string>> = { lb: "j", rb: "l", lt: "ChannelDown", rt: "ChannelUp" };

/** The player over the window, unless a dialog open over it has the keys. */
export const openPlayer = () => (modalOpen() ? null : document.querySelector<HTMLElement>("section.player:not(.mini)"));
export const playerQueue = () => openPlayer()?.querySelector(".p-queue");

export function playerCommand(button: string) {
  const open = openPlayer();
  if (!open || !Object.hasOwn(PLAYER, button)) return;
  return (open.classList.contains("lv-player") ? LIVE : PLAYER)[button as PlayerButton];
}

// A click on the seek bar would seek to a nonexistent pointer position.
export function playOnOK(here: Element | null) {
  const open = openPlayer();
  return open && (here === open || !open.contains(here) || here?.matches(".p-bar"));
}

function reveal(open: HTMLElement) {
  open.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
}

// A device's remote has no Play: there it's the cast button, as when it opens. A card over either has its own way on.
const STARTS = [
  ".p-play",
  ".p-card-actions .p-first",
  ".p-card-actions :is(button, a)",
  ".p-card :is(input, button)",
  ".is-remote .lv-castbtn",
  // Play on a phone, in the middle.
  ".p-big",
];

export function showPlayerControls(nowhere: boolean) {
  const open = openPlayer();
  if (!open) return;
  reveal(open);
  if (!nowhere && document.activeElement !== open) return;
  for (const start of STARTS) {
    const el = open.querySelector<HTMLElement>(start);
    el?.focus({ preventScroll: true });
    if (el && document.activeElement === el) return;
  }
}

// Leave playback shortcuts and seeking on the bar to the player.
export function playerDirection(open: HTMLElement, here: Element | null, key: string, pad: boolean) {
  if (!here || !open.contains(here) || here === open || (here.matches(".p-bar") && across(key))) return "native";
  reveal(open);
  return controlDirection(here, key, pad);
}
