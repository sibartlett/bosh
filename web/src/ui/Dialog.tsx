// Dialogs (DESIGN.md#menus-and-dialogs): a modal `<dialog>` for questions
// and editors, with a heading, a line saying what will happen, and at its
// foot Cancel, then the action, named for what it does (DialogFoot.tsx). The browser traps focus inside it,
// closes it on Escape, and gives focus back when it closes. A dialog that
// edits (`editor`) never saves on its own, and backing out of it with
// changes asks first (DESIGN.md#saving-in-a-dialog; backOut.tsx).
import {
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useId,
  useRef,
  type ReactNode,
  type Ref,
  type RefObject,
  type SyntheticEvent,
} from "react";
import { useTranslation } from "react-i18next";
import { DiscardQuestion, useBackOut, useFormChanged } from "./backOut";
import { IconButton } from "./Button";
import { cx } from "./cx";
import { InDialog } from "./DialogFoot";
import { DialogHead } from "./DialogHead";
import { focusFirst, useStayed } from "./errorFocus";
import { Icon, type IconName } from "./Icon";
import { closeModal, dialogSurface, isOwn, showModal } from "./modal";

/** What a dialog that edits says of its changes. */
export type Editor = {
  /**
   * Something changed since it opened. Left out, the dialog's own
   * controls are compared with their values when it opened.
   */
  dirty?: boolean;
  /** Saving: it can't be closed, and Cancel waits. */
  saving?: boolean;
  /** The question's line: "Your changes to Tenet's details aren't saved." */
  discard?: string;
};

/**
 * A `<dialog>` of its own, shown as a modal while it's drawn: `opened`
 * runs once it shows (to place focus), and it closes as it goes. Given
 * `onClose`, Escape and a click on the backdrop call it; spread what it
 * gives on the `<dialog>`.
 */
export function useModal(options: { onClose?: () => void; opened?: (element: HTMLDialogElement) => void } = {}): {
  ref: RefObject<HTMLDialogElement | null>;
  onCancel?: (event: SyntheticEvent) => void;
  onClick?: (event: { target: EventTarget }) => void;
} {
  const ref = useRef<HTMLDialogElement>(null);
  const opened = useEffectEvent((element: HTMLDialogElement) => options.opened?.(element));
  // Close before React detaches the dialog so focus can go back to its opener.
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    showModal(element);
    opened(element);
    return () => {
      if (element.open) closeModal(element);
    };
  }, []);
  const { onClose } = options;
  if (!onClose) return { ref };
  return {
    ref,
    onCancel: (event) => {
      if (!isOwn(event)) return;
      // Escape: the page closes it, by drawing it no more.
      event.preventDefault();
      onClose();
    },
    onClick: (event) => {
      // A click on the backdrop closes it.
      if (event.target === ref.current) onClose();
    },
  };
}

export function Dialog(props: {
  open: boolean;
  /** Escape, Cancel, or whatever else closes it. */
  onClose: () => void;
  title: string;
  /** What will happen. */
  description?: ReactNode;
  /** The id of what says it, drawn in the dialog's body (beside `description`, or instead). */
  describedBy?: string;
  /** What it holds, its `DialogFoot` last. */
  children?: ReactNode;
  className?: string;
  /** Narrower, for a question with one field. */
  narrow?: boolean;
  /** A drawn icon in a chip above the heading. */
  icon?: IconName;
  /** The heading, for focus to go to when what the dialog says changes. */
  headingRef?: Ref<HTMLHeadingElement>;
  /** It edits: backing out with changes asks "Discard changes?" first. */
  editor?: Editor;
  /**
   * What it sent isn't answered yet: Escape waits, and shut by the browser all
   * the same (a second one), it's shown again as it was, for the answer.
   */
  held?: boolean;
  /** A close button at its top right. */
  closeButton?: boolean;
  /** The page's address opens it, so the browser's Back leaves it as it does any page. */
  addressed?: boolean;
}) {
  const { t } = useTranslation("ui");
  const dialog = useRef<HTMLDialogElement>(null);
  const id = useId();
  const editing = props.editor !== undefined;
  const formChanged = useFormChanged(dialog, props.open && editing && props.editor?.dirty === undefined);
  const dirty = editing && (props.editor?.dirty ?? formChanged);
  const saving = editing && !!props.editor?.saving;
  const out = useBackOut(dialog, props.open && editing, { dirty, saving, onClose: props.onClose });
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (props.open && !element.open) showModal(element);
    else if (!props.open && element.open) closeModal(element);
  }, [props.open]);
  // Close before React detaches the dialog so focus can go back to its opener.
  useLayoutEffect(() => {
    const element = dialog.current;
    return () => {
      if (element?.open) closeModal(element);
    };
  }, []);
  // Save refused, by the form's own check or by the server: focus goes to
  // the first field in error, unless the person moved to another meanwhile.
  const stayed = useStayed(saving);
  const was = useRef(saving);
  const toError = () => {
    if (!was.current) focusFirst(dialog.current);
  };
  useEffect(() => {
    const refused = was.current && !saving && props.open;
    was.current = saving;
    if (refused && stayed()) toError();
  }, [saving, props.open]);
  /** What had focus in it last: shown again, it has it again. */
  const lastFocus = useRef<HTMLElement | null>(null);
  const backOut = editing ? out.backOut : () => !props.held && props.onClose();
  return (
    <dialog
      ref={dialog}
      data-nav-rows=""
      data-addressed={props.addressed || undefined}
      aria-labelledby={`${id}-title`}
      aria-describedby={
        [props.description && `${id}-description`, props.describedBy].filter(Boolean).join(" ") || undefined
      }
      onClose={(event) => {
        // Closed by the browser itself (a second Escape): the page hears it.
        // Not a close the page asked for, heard after it opened it again.
        if (!isOwn(event) || !props.open || event.currentTarget.open) return;
        // An editor with changes, or saving, is shown again, and asks.
        if (editing && (dirty || saving)) {
          showModal(event.currentTarget);
          out.backOut();
          return;
        }
        if (props.held) {
          const had = lastFocus.current;
          showModal(event.currentTarget);
          had?.focus();
          return;
        }
        props.onClose();
      }}
      onFocus={(event) => (lastFocus.current = event.target)}
      onCancel={(event) => {
        if (!isOwn(event)) return;
        // Escape: the page decides, by `open`.
        event.preventDefault();
        backOut();
      }}
      // Once the form has drawn what its check found.
      onSubmit={editing ? () => requestAnimationFrame(toError) : undefined}
      onPointerDown={editing ? out.handlers.onPointerDown : undefined}
      onClick={editing ? out.handlers.onClick : undefined}
      className={cx(
        "m-auto rounded-lg p-6",
        dialogSurface,
        props.narrow ? "w-[min(26rem,calc(100vw-32px))]" : "w-[min(32rem,calc(100vw-32px))]",
        props.className,
      )}
    >
      {props.open && (
        <InDialog value={{ editing, backOut, dirty, saving }}>
          <div className="flex flex-col gap-4">
            {props.icon && (
              <span className="grid size-11 place-items-center rounded-md bg-tint-soft text-primary-soft">
                <Icon name={props.icon} className="size-[22px]" />
              </span>
            )}
            <DialogHead>
              {props.closeButton && (
                <IconButton
                  icon="close"
                  label={t("dialog.close")}
                  className="absolute top-4 right-4"
                  disabled={saving}
                  onClick={backOut}
                />
              )}
              <h2
                id={`${id}-title`}
                ref={props.headingRef}
                tabIndex={props.headingRef ? -1 : undefined}
                className={cx("font-display text-heading focus:outline-none", props.closeButton && "pr-12")}
              >
                {props.title}
              </h2>
            </DialogHead>
            {props.description && (
              <p id={`${id}-description`} className="text-base text-ink-soft">
                {props.description}
              </p>
            )}
            {props.children}
          </div>
        </InDialog>
      )}
      {props.open && editing && (
        <DiscardQuestion open={out.asking} body={props.editor?.discard} onKeep={out.keep} onDiscard={out.discard} />
      )}
    </dialog>
  );
}
