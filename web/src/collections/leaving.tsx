// Leaving the editor with changes not saved (DESIGN.md, the editor): a
// link elsewhere, the browser's Back, the top bar's search, another profile
// and Sign out ask first, in the app's question before what can't be undone
// (AskFirst), and closing or reloading the tab asks as the browser does.
// Cancel, and the way back marked as it (`data-discards`), leave without
// asking: they say what they do.
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation } from "react-router";
import { guardBack } from "../shell/dialogHistory";
import { AskFirst } from "../ui";
import { followLink, linkLeaving } from "../ui/backOut";

/** How long Back may take to leave before the page is taken as staying: there was nowhere to go. */
const STAYED_MS = 3000;

/** The link an ordinary click in `event` leaves this page by, if it's one to stop. */
function leavingBy(event: MouseEvent, here: string): HTMLAnchorElement | null {
  const link = linkLeaving(event);
  if (!link || link.dataset.discards !== undefined) return null;
  // A link to a place on this page isn't leaving it.
  const to = new URL(link.href, location.href);
  return to.pathname + to.search === here ? null : link;
}

/** The page asking before it's left, if one is: given what leaving does, and what staying does. */
let asking: ((leave: () => void, stay?: () => void) => void) | null = null;

/**
 * Does `leave`, a way out of the page that isn't a link (the search field,
 * another profile, Sign out), once the page with changes not saved has
 * asked; else `stay`.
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
  const { pathname, search } = useLocation();
  const here = pathname + search;
  const [asked, setAsked] = useState<{ leave: () => void; stay?: () => void } | null>(null);
  useEffect(() => {
    if (!unsaved) return;
    const click = (event: MouseEvent) => {
      const link = leavingBy(event, here);
      if (link === null) return;
      // Nothing else acts on the click (the link's own handler, a menu's,
      // the router's) until it's answered; Leave clicks it again.
      event.preventDefault();
      event.stopPropagation();
      setAsked({
        leave: () => followLink(link),
      });
    };
    // The latest way out asked for is the one Leave takes (the search
    // field asks again with each key).
    const ask = (leave: () => void, stay?: () => void) => setAsked((was) => ({ leave, stay: stay ?? was?.stay }));
    const unload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      // Older browsers ask only with this set.
      event.returnValue = "";
    };
    let unguard = () => {};
    let stayed: ReturnType<typeof setTimeout> | undefined;
    const listen = () => {
      asking = ask;
      // Before the router's own handler sees the click.
      document.addEventListener("click", click, true);
      window.addEventListener("beforeunload", unload);
      unguard = guardBack((back) =>
        ask(() => {
          // Back may go to another site, which the browser would ask about again.
          stop();
          back();
          stayed = setTimeout(listen, STAYED_MS);
        }),
      );
    };
    const stop = () => {
      clearTimeout(stayed);
      if (asking === ask) asking = null;
      document.removeEventListener("click", click, true);
      window.removeEventListener("beforeunload", unload);
      unguard();
    };
    listen();
    return stop;
  }, [unsaved, here]);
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
