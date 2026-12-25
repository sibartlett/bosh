// A control that goes off while it has focus: a browser takes focus from a
// real `disabled`, and a keyboard or a remote loses its place.
import { useState, type FocusEvent, type FocusEventHandler } from "react";

type Focuses<E extends Element> = { onFocus?: FocusEventHandler<E>; onBlur?: FocusEventHandler<E> };

/**
 * What a control takes to be `off`: a real `disabled` only while it isn't
 * what has focus, or once focus has left it; till then `aria-disabled`, and
 * what it does is the control's own to refuse. `reachable`: focus can come
 * to it, too.
 */
export function useOff<E extends Element>(off: boolean, { onFocus, onBlur }: Focuses<E>, reachable = false) {
  const [focused, setFocused] = useState(false);
  const focusable = reachable || focused;
  return {
    disabled: off && !focusable,
    "aria-disabled": off && focusable ? true : undefined,
    onFocus: (event: FocusEvent<E>) => {
      setFocused(true);
      onFocus?.(event);
    },
    onBlur: (event: FocusEvent<E>) => {
      // Leaving the window, it keeps its place for when the person is back.
      if (document.activeElement !== event.currentTarget) setFocused(false);
      onBlur?.(event);
    },
  };
}
