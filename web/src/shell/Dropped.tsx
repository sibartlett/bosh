// A change the person made that was dropped, as another tab switched
// profile (specs/web.md#two-tabs-one-session): said once at the top of the
// page, to whoever is there now, without saying whose it was or what. Gone
// once they go to another page.
import { useEffect, useLayoutEffect, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigationType } from "react-router";
import { droppedSaid, isDropped, onDropped } from "../askedAs";
import { Notice } from "../ui";

/** The notice, on a page's own spacing. */
export function useDropped(className: string) {
  const { t } = useTranslation();
  const dropped = useSyncExternalStore(onDropped, isDropped);
  // Where the page was scrolled to was the last profile's.
  useEffect(() => {
    if (dropped) window.scrollTo(0, 0);
  }, [dropped]);
  const { pathname } = useLocation();
  const how = useNavigationType();
  // Before it's painted, so a page gone to since never shows it.
  useLayoutEffect(() => {
    if (dropped) droppedSaid(pathname, how === "REPLACE");
  }, [dropped, pathname, how]);
  return dropped && <Notice tone="problem" alert className={className} title={t("server.switched")} />;
}

export function Dropped() {
  return useDropped("mb-6");
}
