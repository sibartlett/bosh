/** A component keeps the key (native), consumes it (handled), or exits
 * to spatial navigation. A target requests a move through the shell. */
export type Direction = "native" | "handled" | "exit" | HTMLElement;
export interface Navigation {
  from: Element;
  key: string;
  pad: boolean;
  /** A desktop's own, not a TV's remote or a controller. */
  keyboard: boolean;
  nearest: (within: HTMLElement[]) => HTMLElement | null;
  rail: () => HTMLElement | undefined;
}
export type Handler = (input: Navigation) => Direction | undefined;

export const across = (key: string) => key === "ArrowLeft" || key === "ArrowRight";

/** Whether the key moves toward the end of the line in the element's writing direction. */
export function forward(el: Element, key: string) {
  return (key === "ArrowRight") !== (getComputedStyle(el).direction === "rtl");
}

/**
 * Whether the key moves toward the sidebar: Left, or Right where the page
 * reads right to left and the sidebar is on that side. By the page's own
 * direction: a field of an address keeps its own in either.
 */
export function outward(key: string) {
  return across(key) && !forward(document.documentElement, key);
}

/** Past a row's last stop: toward the sidebar goes to it, away from it stays. */
export function edge(key: string, rail: Navigation["rail"]): Direction {
  return outward(key) ? (rail() ?? "exit") : "handled";
}

// Stateful components can handle a move with their own current state.
const local = new WeakMap<Element, Handler>();
export function bindDirection(element: Element, handler: Handler) {
  local.set(element, handler);
  return () => {
    local.delete(element);
  };
}
export const localDirection: Handler = (input) => local.get(input.from)?.(input);
