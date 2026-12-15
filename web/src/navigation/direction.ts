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

// Stateful components can handle a move with their own current state.
const local = new WeakMap<Element, Handler>();
export function bindDirection(element: Element, handler: Handler) {
  local.set(element, handler);
  return () => {
    local.delete(element);
  };
}
export const localDirection: Handler = (input) => local.get(input.from)?.(input);
