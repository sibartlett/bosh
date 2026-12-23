import { focusable, shown } from "../ui/focusable";
import { controlDirection } from "./controls";
import { across, edge, type Handler } from "./direction";

/** The controls of a page's row of tools (`data-nav-toolbar`), such as Sort and New collection. */
export const tools = (bar: Element) =>
  [...bar.querySelectorAll<HTMLElement>(focusable)].filter((el) => !el.matches(":disabled") && shown(el));

/**
 * Left and Right along a row of tools, however far apart they're drawn: a
 * tab above can be nearer than the next tool.
 */
export const toolbar: Handler = ({ from, key, pad, nearest, rail }) => {
  const bar = across(key) && from.closest("[data-nav-toolbar]");
  if (!bar) return;
  const own = controlDirection(from, key, pad);
  if (own !== "exit") return own;
  return nearest(tools(bar).filter((el) => el !== from)) ?? edge(key, rail);
};
