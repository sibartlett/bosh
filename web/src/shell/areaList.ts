// On a TV, the list of areas beside Settings' and Account's pages stays put
// and scrolls on its own, as the sidebar does, so a page low in it opens at
// its top (DESIGN.md#focus-and-keyboard, "A TV's remote"; tv.css draws it).
import { useLayoutEffect, useRef } from "react";
import { currentList } from "../navigation/rows";
import { showInAreaList } from "../navigation/scroll";
import { useTvMode } from "./tv";

// Every address draws its page anew (App.tsx), the list with it: it keeps its place from one to the next.
let left: { list: string | null; at: number } | undefined;

/** For the list: keeps it as tall as the screen has room for, with the area you're in, or the one with focus, in sight. */
export function useAreaList() {
  const ref = useRef<HTMLElement>(null);
  const tv = useTvMode();
  useLayoutEffect(() => {
    const list = ref.current;
    if (!list || !tv) return;
    const name = list.getAttribute("aria-label");
    if (left?.list === name) list.scrollTop = left.at;
    const reveal = () => {
      const here = document.activeElement;
      const link = here instanceof HTMLElement && list.contains(here) ? here : currentList();
      if (link) showInAreaList(link);
    };
    const show = () => {
      // Where it starts on the page, in the page's own sizes: a notice or the server's bar can be above it.
      let top = 0;
      for (let el = list.parentElement; el && el !== document.body; el = el.offsetParent as HTMLElement | null)
        top += el.offsetTop;
      list.style.setProperty("--list-top", `${top}px`);
      reveal();
    };
    show();
    // An area listed once its own data arrives moves those below it.
    const sized = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(show);
    for (const el of [...list.children, ...document.querySelectorAll("[data-tv=bar]")]) sized?.observe(el);
    const main = list.closest("main");
    const changed = new MutationObserver(show);
    if (main) changed.observe(main, { childList: true });
    window.addEventListener("resize", show);
    // Out of the list with nothing chosen: back to the area you're in.
    const away = (event: FocusEvent) => event.relatedTarget && !list.contains(event.relatedTarget as Node) && reveal();
    list.addEventListener("focusout", away);
    return () => {
      sized?.disconnect();
      changed.disconnect();
      window.removeEventListener("resize", show);
      list.removeEventListener("focusout", away);
      left = { list: name, at: list.scrollTop };
      queueMicrotask(() => (left = undefined));
    };
  }, [tv]);
  return ref;
}
