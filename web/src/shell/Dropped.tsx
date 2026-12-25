// A change the person made that was dropped, as another tab switched
// profile, or a switch here didn't wait it out (specs/web.md#two-tabs-one-session): said once at the top of the
// page, to whoever is there now, without saying whose it was or what. Gone
// once they go to another page.
import { useEffect, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigationType } from "react-router";
import { droppedOn, isDroppedHere, isDroppedRead, onDropped, openedPage, whichDropped } from "../askedAs";
import { isPlayer } from "../player/layer";
import { Notice } from "../ui";

/** The notice, on a page's own spacing. */
export function useDropped(className: string) {
  const { t } = useTranslation();
  const { pathname } = useLocation();
  const sentOn = useNavigationType() === "REPLACE";
  const which = useSyncExternalStore(onDropped, whichDropped);
  const dropped = which !== 0 && !isDroppedRead(pathname, sentOn);
  // Where the page was scrolled to was the last profile's.
  useEffect(() => {
    if (dropped) window.scrollTo(0, 0);
  }, [dropped]);
  useEffect(() => {
    if (which) droppedOn(pathname, sentOn);
  }, [which, pathname, sentOn]);
  return (
    dropped && (
      <Notice
        tone="problem"
        alert
        className={className}
        title={isDroppedHere() ? t("server.leftBehind") : t("server.switched")}
      />
    )
  );
}

export function Dropped() {
  return useDropped("mb-6");
}

/**
 * On every page, those outside the shell too, which say nothing (the
 * player, who's watching): opened after the page that said it, they mean
 * it's read, so it isn't said again on the way back. The player isn't
 * where a switch sends anyone, however its address is reached.
 */
export function DroppedRead() {
  const { pathname } = useLocation();
  const sentOn = useNavigationType() === "REPLACE" && !isPlayer(pathname);
  useEffect(() => openedPage(pathname, sentOn), [pathname, sentOn]);
  return null;
}
