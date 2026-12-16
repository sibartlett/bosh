/** A component keeps the key (native), consumes it (handled), or exits
 * to spatial navigation. A target requests a move through the shell. */
export type Direction = "native" | "handled" | "exit" | HTMLElement;
export interface Navigation {
  from: Element;
  key: string;
  pad: boolean;
  nearest: (within: HTMLElement[]) => HTMLElement | null;
  rail: () => HTMLElement | undefined;
}
export type Handler = (input: Navigation) => Direction | undefined;

export const across = (key: string) => key === "ArrowLeft" || key === "ArrowRight";

/** Whether the key moves toward the end of the line in the element's writing direction. */
export function forward(el: Element, key: string) {
  return (key === "ArrowRight") !== (getComputedStyle(el).direction === "rtl");
}

/** Past a row's last stop: Left goes to the sidebar, Right stays. */
export function edge(key: string, rail: Navigation["rail"]): Direction {
  return key === "ArrowLeft" ? (rail() ?? "exit") : "handled";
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
