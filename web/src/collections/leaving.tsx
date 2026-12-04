// Leaving the editor with changes not saved (DESIGN.md, the editor): a
// link elsewhere asks first, in the app's question before what can't be
// undone (AskFirst), and closing or reloading the tab asks as the browser
// does. Cancel, and the way back marked as it (`data-discards`), leave
// without asking: they say what they do.
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router";
import { AskFirst } from "../settings/common";

/** Where an ordinary click on `event`'s link goes in this app, if it's one to stop. */
function leavingTo(event: MouseEvent, here: string): string | null {
  if (event.defaultPrevented || event.button !== 0) return null;
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return null;
  const link = (event.target as Element | null)?.closest?.("a[href]");
  if (!(link instanceof HTMLAnchorElement)) return null;
  if (link.dataset.discards !== undefined || link.hasAttribute("download")) return null;
  if (link.target && link.target !== "_self") return null;
  const to = new URL(link.href, location.href);
  if (to.origin !== location.origin) return null;
  const there = to.pathname + to.search;
  // A link to a place on this page isn't leaving it.
  if (there === here) return null;
  return there + to.hash;
}

/**
 * While `unsaved`, leaving asks first. Gives the question to draw, when
 * one is asked; its Leave goes where the link went.
 */
export function useLeaving(unsaved: boolean, said: string) {
  const { t } = useTranslation("collections");
  const navigate = useNavigate();
  const { pathname, search } = useLocation();
  const here = pathname + search;
  const [asked, setAsked] = useState<string | null>(null);
  useEffect(() => {
    if (!unsaved) return;
    const click = (event: MouseEvent) => {
      const to = leavingTo(event, here);
      if (to === null) return;
      event.preventDefault();
      event.stopPropagation();
      setAsked(to);
    };
    const unload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      // Older browsers ask only with this set.
      event.returnValue = "";
    };
    // Before the router's own handler sees the click.
    document.addEventListener("click", click, true);
    window.addEventListener("beforeunload", unload);
    return () => {
      document.removeEventListener("click", click, true);
      window.removeEventListener("beforeunload", unload);
    };
  }, [unsaved, here]);
  return asked === null ? null : (
    <AskFirst
      title={t("leave.title")}
      confirm={t("leave.leave")}
      onConfirm={() => {
        setAsked(null);
        void navigate(asked);
      }}
      onCancel={() => setAsked(null)}
    >
      <p>{said}</p>
    </AskFirst>
  );
}
