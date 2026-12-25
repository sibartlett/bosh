// The browser's passkey window, opened for one form: closed with it, or as
// the person goes on another way, and then nothing's done with an answer
// (specs/accounts.md#passkeys).
import { useEffect, useRef } from "react";

/**
 * `open` gives the signal for the window a form is about to open, closing
 * one still open; `close` closes it. It closes as the form goes, too. An
 * answer that comes all the same is dropped (`askPasskey`, `makePasskey`):
 * with the signal aborted, there's nothing to send or say.
 */
export function usePasskeyWindow() {
  const shown = useRef<AbortController | null>(null);
  const close = () => {
    shown.current?.abort();
    shown.current = null;
  };
  const open = () => {
    close();
    shown.current = new AbortController();
    return shown.current.signal;
  };
  useEffect(() => close, []);
  return { open, close };
}
