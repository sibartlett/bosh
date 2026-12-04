// Leaving the editor with changes not saved (DESIGN.md, the editor): a
// link elsewhere, the top bar's search and Sign out ask first, in the app's
// question before what can't be undone (AskFirst), and closing or reloading
// the tab asks as the browser does. Cancel, and the way back marked as it
// (`data-discards`), leave without asking: they say what they do. The
// browser's Back isn't asked about: the app's router can't hold it.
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

/** The page asking before it's left, if one is: given what leaving does, and what staying does. */
let asking: ((leave: () => void, stay?: () => void) => void) | null = null;

/**
 * Does `leave`, a way out of the page that isn't a link (the search field,
 * Sign out), once the page with changes not saved has asked; else `stay`.
 */
export function leaveThen(leave: () => void, stay?: () => void) {
  if (asking) asking(leave, stay);
  else leave();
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
  const [asked, setAsked] = useState<{ leave: () => void; stay?: () => void } | null>(null);
  useEffect(() => {
    if (!unsaved) return;
    const click = (event: MouseEvent) => {
      const to = leavingTo(event, here);
      if (to === null) return;
      // Nothing else acts on the click (the link's own handler, the
      // router's) until it's answered.
      event.preventDefault();
      event.stopPropagation();
      setAsked({ leave: () => void navigate(to) });
    };
    // The latest way out asked for is the one Leave takes (the search
    // field asks again with each key).
    const ask = (leave: () => void, stay?: () => void) => setAsked({ leave, stay });
    asking = ask;
    const unload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      // Older browsers ask only with this set.
      event.returnValue = "";
    };
    // Before the router's own handler sees the click.
    document.addEventListener("click", click, true);
    window.addEventListener("beforeunload", unload);
    return () => {
      if (asking === ask) asking = null;
      document.removeEventListener("click", click, true);
      window.removeEventListener("beforeunload", unload);
    };
  }, [unsaved, here, navigate]);
  return asked === null ? null : (
    <AskFirst
      title={t("leave.title")}
      confirm={t("leave.leave")}
      onConfirm={() => {
        setAsked(null);
        asked.leave();
      }}
      onCancel={() => {
        setAsked(null);
        asked.stay?.();
      }}
    >
      <p>{said}</p>
    </AskFirst>
  );
}
