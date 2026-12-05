// Collapsing the sidebar to its icons (DESIGN.md#the-shell, "Collapsing the
// sidebar"; mockups/web/rail.js). Styles are sidebar.css.
//
// The choice is this browser's, like Light or dark: it depends on the
// window, not the person (`bosh-sidebar` in local storage, "expanded" or
// "collapsed"). Until someone chooses, the sidebar follows the window:
// collapsed below 1024px where the pointer hovers (so the names can show
// beside the icons), expanded from there and on touch screens. A choice
// holds at every width. It applies from 681px: phones have the bottom bar,
// and TV browsers keep their sidebar as it is, with no control. A short
// window (500px tall or less: a phone on its side) keeps to the icons
// whatever was chosen, its control hidden and `[` doing nothing, so the
// page gets the width its rows need; the choice stands for when it's tall.
import { useSyncExternalStore } from "react";
import { watchTv } from "./tv";

export type SidebarChoice = "expanded" | "collapsed";

const key = "bosh-sidebar";
const narrowQuery = "(max-width: 1023px) and (hover: hover) and (pointer: fine)";
const shortQuery = "(min-width: 681px) and (max-height: 500px)";

export function storedSidebar(): SidebarChoice | null {
  try {
    const kept = localStorage.getItem(key);
    return kept === "expanded" || kept === "collapsed" ? kept : null;
  } catch {
    return null;
  }
}

/** This page's choice: what's kept, then what's chosen, even if keeping it is refused. */
let current: SidebarChoice | null | undefined;
const choice = () => (current === undefined ? (current = storedSidebar()) : current);
const watchers = new Set<() => void>();

function narrow(): boolean {
  return globalThis.matchMedia?.(narrowQuery).matches ?? false;
}

/** A short window (a phone on its side), which keeps to the icons. */
export function shortWindow(): boolean {
  return globalThis.matchMedia?.(shortQuery).matches ?? false;
}

/** Whether this is a TV's browser (shell/tv.ts), which keeps its own sidebar. */
export function onTv(): boolean {
  return document.documentElement.classList.contains("tv");
}

function collapsedNow(): boolean {
  if (onTv()) return false;
  if (shortWindow()) return true;
  const chosen = choice();
  return chosen ? chosen === "collapsed" : narrow();
}

function watch(changed: () => void) {
  watchers.add(changed);
  const query = globalThis.matchMedia?.(narrowQuery);
  query?.addEventListener?.("change", changed);
  const short = globalThis.matchMedia?.(shortQuery);
  short?.addEventListener?.("change", changed);
  // A controller connecting turns TV mode on, whose sidebar keeps to its icons.
  const unwatchTv = watchTv(changed);
  return () => {
    watchers.delete(changed);
    query?.removeEventListener?.("change", changed);
    short?.removeEventListener?.("change", changed);
    unwatchTv();
  };
}

// Chosen in another tab: this one follows, as its next page load would.
if (typeof window !== "undefined") {
  window.addEventListener("storage", (event) => {
    if (event.key !== null && event.key !== key) return;
    current = storedSidebar();
    watchers.forEach((changed) => changed());
  });
}

/** Whether the sidebar is collapsed to its icons now. */
export function useSidebarCollapsed(): boolean {
  return useSyncExternalStore(watch, collapsedNow);
}

/** Keeps a choice in this browser, or none (`null`) to follow the window again. */
export function chooseSidebar(next: SidebarChoice | null) {
  current = next;
  try {
    if (next) localStorage.setItem(key, next);
    else localStorage.removeItem(key);
  } catch {
    // Storage refused: kept for this page only.
  }
  watchers.forEach((changed) => changed());
}

/** Collapses an open sidebar, or opens a collapsed one. */
export function toggleSidebar() {
  // A short window keeps to the icons: the choice stays as it was.
  if (shortWindow()) return;
  chooseSidebar(collapsedNow() ? "expanded" : "collapsed");
}

/** Forgets this page's choice, so the next look reads what's kept: for tests. */
export function forgetSidebar() {
  current = undefined;
}

const mac = () => {
  const nav = globalThis.navigator as (Navigator & { userAgentData?: { platform?: string } }) | undefined;
  return /Mac|iPhone|iPad|iPod/.test(nav?.userAgentData?.platform || nav?.platform || "");
};

/**
 * Whether a key press is `[` for the sidebar: as typed, so layouts that
 * need AltGr (Ctrl+Alt on Windows) or Option on a Mac for it still work,
 * but never with Cmd, Ctrl alone, or Alt alone off a Mac (those are the
 * browser's); held down, it doesn't repeat. Not in a field, an open menu
 * or dialog, or the player (the small one aside), and not on phones or TVs.
 */
export function isSidebarKey(event: KeyboardEvent): boolean {
  if (event.key !== "[" || event.repeat || event.metaKey || event.defaultPrevented) return false;
  const onMac = mac();
  const altGr =
    event.getModifierState?.("AltGraph") ||
    (!onMac && event.ctrlKey && event.altKey) ||
    (onMac && event.altKey && !event.ctrlKey);
  if (!altGr && (event.ctrlKey || event.altKey)) return false;
  const target = event.target instanceof Element ? event.target : null;
  if (
    target?.closest(
      'input, textarea, select, [contenteditable]:not([contenteditable="false"]), dialog, [role=dialog], [aria-modal="true"]',
    )
  )
    return false;
  // An open menu sits beside its button; moving the page would leave it behind.
  if (document.querySelector("dialog[open], [role=dialog], [aria-modal='true']")) return false;
  try {
    if (document.querySelector("[popover]:popover-open")) return false;
  } catch {
    // A browser without popovers has none open.
  }
  if (document.querySelector("section.player:not(.mini)")) return false;
  if (onTv() || window.innerWidth <= 680) return false;
  return true;
}
