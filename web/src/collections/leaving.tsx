// Leaving the editor with changes not saved (DESIGN.md, the editor): a
// link elsewhere, the browser's Back, the top bar's search and bell, the
// small player opened whole, another profile and Sign out ask first, in the
// app's question before what can't be undone (AskFirst), and closing or
// reloading the tab asks as the browser does. Cancel, and the way back marked
// as it (`data-discards`), leave without asking: they say what they do.
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router";
import { guardBack } from "../shell/dialogHistory";
import { AskFirst } from "../ui";
import { dialogUnsaved, followLink, linkLeaving, useDroppedOnSwitch } from "../ui/backOut";

/** How long a Back that was agreed to may take to leave. */
const LEAVING_MS = 3000;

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

/** Whether the page has changes not saved, and asks before it's left. */
export const asksFirst = () => asking !== null;

/**
 * Does `leave`, a way out of the page that isn't a link (the search field, the
 * bell, the small player, another profile, Sign out), once the page with
 * changes not saved has asked; else `stay`. Under a dialog with changes of its
 * own, only the system's Next gets here, which leaves the page as it is
 * (player/unpressed.ts).
 */
export function leaveThen(leave: () => void, stay?: () => void) {
  if (asking && !dialogUnsaved()) asking(leave, stay);
  else leave();
}

/**
 * While `unsaved`, leaving asks first. Gives the question to draw, when
 * one is asked; its Leave goes where the link went, or for a Back with
 * nothing behind the page, to `wayBack`. A switch of profile in another tab
 * can't ask: that they weren't saved is said after.
 */
export function useLeaving(unsaved: boolean, said: string, wayBack: string) {
  const { t } = useTranslation("collections");
  useDroppedOnSwitch(unsaved);
  const { pathname, search } = useLocation();
  const here = pathname + search;
  const navigate = useNavigate();
  const nowhere = useRef(() => {});
  nowhere.current = () => void navigate(wayBack, { replace: true });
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
    asking = ask;
    // Back may go to another site, which the browser would ask about again.
    let leftAt = -Infinity;
    const unload = (event: BeforeUnloadEvent) => {
      if (performance.now() - leftAt < LEAVING_MS) return;
      event.preventDefault();
      // Older browsers ask only with this set.
      event.returnValue = "";
    };
    const unguard = guardBack((back) =>
      ask(() => {
        leftAt = performance.now();
        back(() => nowhere.current());
      }),
    );
    // Before the router's own handler sees the click.
    document.addEventListener("click", click, true);
    window.addEventListener("beforeunload", unload);
    return () => {
      if (asking === ask) asking = null;
      unguard();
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
