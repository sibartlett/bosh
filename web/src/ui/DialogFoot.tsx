// A dialog's foot (DESIGN.md#a-dialogs-buttons): Cancel, then the action, at
// the right. One piece for every dialog, so the order and Cancel's look are
// the same in all of them.
import { createContext, use, type ComponentProps, type ReactNode, type Ref } from "react";
import { Button } from "./Button";
import { cx } from "./cx";
import { useMediaQuery } from "./media";

/** The dialog a foot is in: whether it edits, how to back out of it (asking first if it has changes) and where its Save stands. */
export const InDialog = createContext<{
  editing: boolean;
  backOut: () => void;
  dirty: boolean;
  saving: boolean;
} | null>(null);

/**
 * The buttons at a dialog's end: Cancel, which backs out of it (asking
 * first if it has changes), then `children`, the main action last. An
 * editor's stays in view while a tall dialog's body scrolls, and on phones
 * its buttons share the width.
 */
export function DialogFoot(props: {
  /** What backs out of it: Cancel, or Close where there's nothing to call off. None on one with only an OK. */
  cancel?: string;
  /** Does this instead of backing out of the dialog it's in. */
  onCancel?: () => void;
  /** Cancel waits too, for the answer to what was sent; an editor's does while it saves. */
  waits?: boolean;
  cancelRef?: Ref<HTMLButtonElement>;
  /** Removing what the dialog edits, at the foot's other end; on phones, under the rest. */
  remove?: { label: string; onClick: () => void };
  children?: ReactNode;
}) {
  const dialog = use(InDialog);
  // Moved in the page, not only drawn there, so Tab and a screen reader follow what's seen.
  const removeUnder = useMediaQuery("(max-width: 480px)");
  const remove = props.remove && (
    <Button
      kind="quiet-danger"
      className={removeUnder ? "!basis-full justify-start !px-0" : "mr-auto"}
      disabled={dialog?.saving}
      onClick={props.remove.onClick}
    >
      {props.remove.label}
    </Button>
  );
  return (
    <div
      className={cx(
        "flex flex-wrap items-center justify-end gap-3",
        dialog?.editing &&
          "dialog-save sticky -bottom-6 z-[1] -mx-6 -mb-6 border-t border-line bg-raised px-6 pt-4 pb-6 max-[480px]:*:flex-1",
      )}
    >
      {!removeUnder && remove}
      {props.cancel && (
        <Button
          kind="quiet"
          ref={props.cancelRef}
          disabled={props.waits || (!props.onCancel && dialog?.saving)}
          onClick={() => (props.onCancel ?? dialog?.backOut)?.()}
        >
          {props.cancel}
        </Button>
      )}
      {props.children}
      {removeUnder && remove}
    </div>
  );
}

/**
 * Save, or what it does ("Save the PIN"), in a dialog that edits: grayed
 * out but still focusable until something changes, and again once it's put
 * back, or while it saves. Then neither it nor Enter in a field does
 * anything. It's the dialog's main action, so it always looks like one.
 */
export function DialogSave({
  ready,
  busy,
  children,
  ...rest
}: Omit<ComponentProps<typeof Button>, "aria-disabled" | "disabled" | "kind"> & {
  /**
   * Whether there's something to save, where that isn't whether something
   * changed: a dialog can open with it (a password made up for you).
   */
  ready?: boolean;
}) {
  const dialog = use(InDialog);
  const off = !!dialog?.saving || !(ready ?? dialog?.dirty ?? true);
  return (
    <Button
      type="submit"
      {...rest}
      kind="primary"
      busy={busy}
      aria-disabled={off}
      onClick={(event) => {
        // Enter in a field presses it too, so the form isn't sent either.
        if (off) event.preventDefault();
        else rest.onClick?.(event);
      }}
    >
      {children}
    </Button>
  );
}
