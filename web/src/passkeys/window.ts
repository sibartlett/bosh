// The browser's passkey window, opened for one form: closed with it, or as
// the person goes on another way, and then nothing's done with an answer
// (specs/accounts.md#passkeys).
import { useEffect, useRef, useState } from "react";

/**
 * `run` opens the window for a form, closing one still open: `ask` gets the
 * signal for it, and sends what it's given itself, before the form is no
 * longer `waiting`. What goes wrong goes to `failed`. `close` closes it, as
 * the form's going does: nothing is sent or said then, though an answer
 * comes all the same (`askPasskey`, `makePasskey`). `open` gives only the
 * signal, for a form that says how it's going itself; once the form has
 * gone, one that's aborted already, so no window opens for it.
 */
export function usePasskeyWindow() {
  const shown = useRef<AbortController | null>(null);
  const gone = useRef(false);
  const [waiting, setWaiting] = useState(false);
  const open = () => {
    shown.current?.abort();
    shown.current = new AbortController();
    if (gone.current) shown.current.abort();
    return shown.current.signal;
  };
  const close = () => {
    shown.current?.abort();
    shown.current = null;
    setWaiting(false);
  };
  const run = async (ask: (signal: AbortSignal) => Promise<void>, failed: (error: unknown) => void) => {
    const signal = open();
    setWaiting(true);
    try {
      await ask(signal);
    } catch (error) {
      if (!signal.aborted) failed(error);
    } finally {
      if (!signal.aborted) setWaiting(false);
    }
  };
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
      shown.current?.abort();
    };
  }, []);
  return {
    waiting,
    open,
    close,
    run: (ask: (signal: AbortSignal) => Promise<void>, failed: (error: unknown) => void) => void run(ask, failed),
  };
}
