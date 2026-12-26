// Focus to a form's first field in error, once the error is drawn, so a
// screen reader reads the field with what's wrong
// (DESIGN.md#form-fields-and-errors). A dialog that edits does it itself.
import { useEffect, useRef, useState, type RefObject } from "react";
import { unchosen } from "../focusNearby";

/**
 * To the first field in error, as the page shows them: one marked
 * `aria-invalid`, or, where the control can't be (a button, a radio),
 * `data-in-error`. With none in error, focus stays where it is.
 */
export function focusFirst(form: ParentNode | null) {
  form?.querySelector<HTMLElement>("[aria-invalid=true], [data-in-error]")?.focus();
}

/**
 * While something is asked of the server (`isPending`), remembers what had focus as it was sent.
 * Once it's answered, says whether the person is still there, rather than moved on to something else.
 * Where one thing can be asked while another still is, `isPending` names which: each is sent from its own place.
 */
export function useStayed(isPending: boolean | string): () => boolean {
  const from = useRef<Element | null>(null);
  useEffect(() => {
    if (isPending) from.current = document.activeElement;
  }, [isPending]);
  return () => {
    const was = from.current;
    from.current = null;
    // A button that can't be pressed meanwhile may lose focus; one in a question goes with it.
    return document.activeElement === was || unchosen() || !was?.isConnected;
  };
}

/**
 * For a form: its ref, and what takes focus to the first field in error
 * when the form's own check finds one: an earlier refusal is forgotten then,
 * so a field put right since isn't the first. When `save` is refused, focus goes there by itself, unless
 * the person moved to something else while they waited.
 */
export function useErrorFocus<Form extends HTMLElement = HTMLFormElement>(save: {
  error: unknown;
  isPending: boolean | string;
  reset?: () => void;
}): [RefObject<Form | null>, () => void] {
  const form = useRef<Form>(null);
  const { error, isPending } = save;
  const stayed = useStayed(isPending);
  // Counted, so the form is drawn again each time before focus moves: with the fields a refusal
  // is of, though the page notes them as it comes, or without what's forgotten.
  const [checks, setChecks] = useState(0);
  useEffect(() => {
    if (error && stayed()) setChecks((n) => n + 1);
  }, [error]);
  useEffect(() => {
    if (checks) focusFirst(form.current);
  }, [checks]);
  const toError = () => {
    if (error) save.reset?.();
    setChecks((n) => n + 1);
  };
  return [form, toError];
}
