// A profile's theme, font set and text size (accounts.md#appearance,
// DESIGN.md#theme): its own, kept on the server, and drawn as
// data-palette, data-fonts and data-size on the root (tokens.css). The
// last profile's is kept in this browser too, so public/theme.js draws it
// before the page does; /api/v1/me confirms or corrects it. Pages before a
// profile is chosen (sign-in, setup, "Who's watching?") stay Bosh's own.

import { useLayoutEffect } from "react";
import type { components } from "../schema";

export type Appearance = components["schemas"]["AppearanceView"];
export type Palette = Appearance["theme"];
export type FontSet = Appearance["fonts"];
export type TextSize = Appearance["size"];

/** The server's lists, in their order, Bosh's own first. */
export const palettes: readonly Palette[] = ["bosh", "tide", "plum", "cocoa", "slate"];
export const fontSets: readonly FontSet[] = ["bosh", "plain", "clear", "marquee"];
export const textSizes: readonly TextSize[] = ["standard", "larger"];

/** Bosh's own: what every profile starts at, and what a name this client doesn't know draws as. */
export const boshLook: Appearance = { theme: "bosh", fonts: "bosh", size: "standard" };

/** Where the last profile's is kept; public/theme.js reads it too. */
const key = "bosh-look";

/** A look as this client can draw it: a name it doesn't know (from a newer server) as Bosh's, or Standard. */
export function known(look: { theme?: unknown; fonts?: unknown; size?: unknown } | null | undefined): Appearance {
  const pick = <T extends string>(list: readonly T[], value: unknown): T => (list.includes(value as T) ? (value as T) : list[0]!);
  return { theme: pick(palettes, look?.theme), fonts: pick(fontSets, look?.fonts), size: pick(textSizes, look?.size) };
}

function stored(): Appearance {
  try {
    const kept = localStorage.getItem(key);
    return known(kept ? (JSON.parse(kept) as Appearance) : null);
  } catch {
    return boshLook;
  }
}

/** The current profile's look, and how many pages before a profile are showing. */
let current: Appearance = stored();
let before = 0;
/** How many of this tab's own choices are still being saved. */
let saving = 0;

function set(name: "palette" | "fonts" | "size", value: string | null) {
  const root = document.documentElement;
  if (value === null) delete root.dataset[name];
  else root.dataset[name] = value;
}

/** Draws the page in the current look, or Bosh's own while a page before a profile shows. */
function paint() {
  const look = before > 0 ? boshLook : current;
  set("palette", look.theme === "bosh" ? null : look.theme);
  set("fonts", look.fonts === "bosh" ? null : look.fonts);
  set("size", look.size === "larger" ? "larger" : null);
  if (before > 0) document.documentElement.dataset.beforeProfile = "";
  else delete document.documentElement.dataset.beforeProfile;
}

/** Draws the page in a profile's look, at once, and keeps it for the next page load. */
export function showLook(look: Appearance) {
  current = known(look);
  try {
    localStorage.setItem(key, JSON.stringify(current));
  } catch {
    // Storage refused: drawn for this page only.
  }
  paint();
}

/** The signed-in profile's look, drawn before the page paints and again whenever it changes (a switch, a change elsewhere). */
export function useProfileLook(look: Appearance | undefined) {
  const { theme, fonts, size } = look ?? {};
  useLayoutEffect(() => {
    // While this tab's own choices are saved, it draws them itself: an
    // earlier one's answer or event mustn't draw over a later choice.
    if (theme !== undefined && saving === 0) showLook(known({ theme, fonts, size }));
  }, [theme, fonts, size]);
}

/** A choice of this tab's being saved: who's signed in's look is drawn by the chooser until each is released. */
export function holdLook(): () => void {
  saving += 1;
  let held = true;
  return () => {
    if (held) saving -= 1;
    held = false;
  };
}

/** Signed out: the next page load starts at Bosh's own, not the last profile's. */
export function dropLook() {
  current = boshLook;
  try {
    localStorage.removeItem(key);
  } catch {
    // Nothing kept.
  }
}

/** A page before a profile is chosen: Bosh's own while it shows, whatever was drawn before. */
export function useBeforeProfile() {
  useLayoutEffect(() => {
    before += 1;
    paint();
    return () => {
      before -= 1;
      paint();
    };
  }, []);
}

/** Forgets the kept look, as a fresh browser would: for tests. */
export function forgetLook() {
  current = boshLook;
  before = 0;
  saving = 0;
  try {
    localStorage.removeItem(key);
  } catch {
    // Nothing kept.
  }
  paint();
}
