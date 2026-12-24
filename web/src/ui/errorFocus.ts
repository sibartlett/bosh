// Focus to a form's first field in error, once the error is drawn, so a
// screen reader reads the field with what's wrong
// (DESIGN.md#form-fields-and-errors). A dialog that edits does it itself.
import { useEffect, useRef, useState, type RefObject } from "react";
import { lost } from "../focusNearby";

/**
 * To the first field in error, as the page shows them: one marked
 * `aria-invalid`, or, where the control can't be (a button, a radio),
 * `data-in-error`. With none in error, focus stays where it is.
 */
export function focusFirst(form: ParentNode | null) {
  form?.querySelector<HTMLElement>("[aria-invalid=true], [data-in-error]")?.focus();
}

/** Whether nobody chose where focus is: a page or a dialog closing puts it on its start too. */
const unchosen = () => lost() || !!document.activeElement?.matches("main, h1");

/**
 * For a form: its ref, and what takes focus to the first field in error
 * when the form's own check finds one: an earlier refusal is forgotten then,
 * so a field put right since isn't the first. When `save` is refused, focus goes
 * there by itself, unless the person moved to something else while they waited.
 */
export function useErrorFocus<Form extends HTMLElement = HTMLFormElement>(save: {
  error: unknown;
  isPending: boolean;
  reset?: () => void;
}): [RefObject<Form | null>, () => void] {
  const form = useRef<Form>(null);
  /** What had focus as it was sent. */
  const from = useRef<Element | null>(null);
  const { error, isPending } = save;
  useEffect(() => {
    if (isPending) from.current = document.activeElement;
  }, [isPending]);
  useEffect(() => {
    if (!error) return;
    const was = from.current;
    from.current = null;
    // A button that can't be pressed meanwhile may lose focus; one in a question goes with it.
    if (document.activeElement === was || unchosen() || !was?.isConnected) focusFirst(form.current);
  }, [error]);
  // Counted, so the form is drawn again each time, without what's forgotten, before focus moves.
  const [checks, setChecks] = useState(0);
  useEffect(() => {
    if (checks) focusFirst(form.current);
  }, [checks]);
  const toError = () => {
    if (error) save.reset?.();
    setChecks(checks + 1);
  };
  return [form, toError];
}
