// The limits editor's three tabs (DESIGN.md#the-limits-editor): Sees at
// the profile's own address, Can do and Profile after it, each its own
// address so it can be linked to and Back steps between them. A line of
// What … sees goes to its tab and its section; the section takes focus
// once its tab is drawn.
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { NavLink, useLocation } from "react-router";
import { useMediaQuery } from "../ui";
import { useTvMode } from "../shell/tv";

export type LimitsTab = "sees" | "can-do" | "profile";

/** The tab an address's last part names: none is Sees; an unknown one, null. */
export function tabOf(slug: string | undefined): LimitsTab | null {
  if (slug === undefined || slug === "") return "sees";
  return slug === "can-do" || slug === "profile" ? slug : null;
}

/** A tab's address, from the profile's own. */
export function tabHref(base: string, tab: LimitsTab): string {
  return tab === "sees" ? base : `${base}/${tab}`;
}

export function LimitsTabs({ base, name }: { base: string; name: string }) {
  const { t } = useTranslation("limits");
  const tabs: [LimitsTab, string][] = [
    ["sees", t("tabs.sees")],
    ["can-do", t("tabs.canDo")],
    ["profile", t("tabs.profile")],
  ];
  return (
    <nav className="section-links lim-tabs" aria-label={t("tabs.label", { name })}>
      {tabs.map(([tab, label]) => (
        <NavLink key={tab} to={tabHref(base, tab)} end>
          {label}
        </NavLink>
      ))}
    </nav>
  );
}

/** Where the editor and its panel take one column (DESIGN.md#the-limits-editor): below 900px. */
const NARROW = "(max-width: 899px)";

/** One column, the panel over the editor: a phone, but never a TV, which keeps the desk's layout. */
export function useStacked(): boolean {
  const phone = useMediaQuery(NARROW);
  const tv = useTvMode();
  return phone && !tv;
}

/** A section's heading, scrolled to the top and focused. */
export function toSection(id: string) {
  const heading = document.getElementById(id);
  if (!heading) return;
  heading.tabIndex = -1;
  heading.scrollIntoView?.({ block: "start" });
  heading.focus({ preventScroll: true });
}

// A section to go to once its tab, at `path`, is drawn.
let pending: { path: string; section: string } | null = null;

/** Goes to `section` once the tab at `path` is drawn. */
export function goOnArrival(path: string, section: string) {
  pending = { path, section };
}

/**
 * Called by a tab once drawn: goes to the section a line of What … sees
 * asked for, after the page's own move to the top on arriving.
 */
export function useArrival() {
  const { pathname } = useLocation();
  useEffect(() => {
    const want = pending;
    if (!want) return;
    // Asked for elsewhere, and no longer wanted.
    if (want.path !== pathname) {
      pending = null;
      return;
    }
    const frame = requestAnimationFrame(() => {
      if (pending === want) pending = null;
      toSection(want.section);
    });
    return () => cancelAnimationFrame(frame);
  }, [pathname]);
}
