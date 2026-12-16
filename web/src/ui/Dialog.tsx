// Dialogs (DESIGN.md#menus-and-dialogs): a modal `<dialog>` for questions
// and editors, with a heading, a line saying what will happen, the action
// named for what it does, and Cancel. The browser traps focus inside it,
// closes it on Escape, and gives focus back when it closes. A dialog that
// edits (`editor`) never saves on its own, and backing out of it with
// changes asks first (DESIGN.md#saving-in-a-dialog; backOut.tsx).
import {
  createContext,
  use,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useId,
  useRef,
  type ReactNode,
  type Ref,
  type RefObject,
} from "react";
import { useTranslation } from "react-i18next";
import { DiscardQuestion, useBackOut, useFormChanged } from "./backOut";
import { Button, IconButton } from "./Button";
import { cx } from "./cx";
import { Icon, type IconName } from "./Icon";
import { closeModal, showModal } from "./modal";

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
  onCancel?: (event: { preventDefault: () => void }) => void;
  onClick?: (event: { target: EventTarget }) => void;
} {
  const ref = useRef<HTMLDialogElement>(null);
  const opened = useEffectEvent((element: HTMLDialogElement) => options.opened?.(element));
  // Close before React detaches the dialog so the browser can restore its opener.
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

/** Backing out of the dialog it's in, asking first if it has changes. */
const BackOut = createContext<{ backOut: () => void; saving: boolean } | null>(null);

export function Dialog(props: {
  open: boolean;
  /** Escape, Cancel, or whatever else closes it. */
  onClose: () => void;
  title: string;
  /** What will happen. */
  description?: ReactNode;
  /** The id of what says it, drawn in the dialog's body (beside `description`, or instead). */
  describedBy?: string;
  children?: ReactNode;
  /** The action, then Cancel. */
  actions?: ReactNode;
  className?: string;
  /** Narrower, for a question with one field. */
  narrow?: boolean;
  /** A drawn icon in a chip above the heading. */
  icon?: IconName;
  /** The heading, for focus to go to when what the dialog says changes. */
  headingRef?: Ref<HTMLHeadingElement>;
  /** It edits: backing out with changes asks "Discard changes?" first. */
  editor?: Editor;
  /** A close button at its top right. */
  closeButton?: boolean;
}) {
  const { t } = useTranslation("ui");
  const dialog = useRef<HTMLDialogElement>(null);
  const id = useId();
  const editing = props.editor !== undefined;
  const formChanged = useFormChanged(dialog, props.open && editing && props.editor?.dirty === undefined);
  const dirty = editing && (props.editor?.dirty ?? formChanged);
  const saving = editing && !!props.editor?.saving;
  const out = useBackOut(dialog, props.open && editing, { dirty, saving, onClose: props.onClose });
  const opener = useRef<Element | null>(null);
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (props.open && !element.open) {
      opener.current = document.activeElement;
      showModal(element);
    } else if (!props.open && element.open) closeModal(element);
  }, [props.open]);
  // Close before React detaches the dialog so the browser can restore its
  // opener. A question asked over it ("Discard changes?") closes after it
  // and would leave focus nowhere: the opener takes it then.
  useLayoutEffect(() => {
    const element = dialog.current;
    return () => {
      if (!element?.open) return;
      closeModal(element);
      const from = opener.current;
      queueMicrotask(() => {
        if (document.activeElement === document.body && from instanceof HTMLElement && from.isConnected) from.focus();
      });
    };
  }, []);
  const backOut = editing ? out.backOut : props.onClose;
  return (
    <dialog
      ref={dialog}
      data-nav-rows=""
      aria-labelledby={`${id}-title`}
      aria-describedby={
        [props.description && `${id}-description`, props.describedBy].filter(Boolean).join(" ") || undefined
      }
      onClose={(event) => {
        // Closed by the browser itself (a second Escape): the page hears it.
        // Not a close the page asked for, heard after it opened it again.
        if (!props.open || event.currentTarget.open) return;
        // An editor with changes, or saving, is shown again, and asks.
        if (editing && (dirty || saving)) {
          showModal(event.currentTarget);
          out.backOut();
          return;
        }
        props.onClose();
      }}
      onCancel={(event) => {
        // Escape: the page decides, by `open`.
        event.preventDefault();
        backOut();
      }}
      onPointerDown={editing ? out.handlers.onPointerDown : undefined}
      onClick={editing ? out.handlers.onClick : undefined}
      className={cx(
        "m-auto rounded-lg border border-line bg-raised p-6 text-ink shadow-lg backdrop:bg-night/50",
        props.narrow ? "w-[min(26rem,calc(100vw-32px))]" : "w-[min(32rem,calc(100vw-32px))]",
        props.className,
      )}
    >
      {props.open && (
        <BackOut value={{ backOut, saving }}>
          <div className="flex flex-col gap-4">
            {props.closeButton && (
              <IconButton
                icon="close"
                label={t("dialog.close")}
                className="absolute top-4 right-4"
                disabled={saving}
                onClick={backOut}
              />
            )}
            {props.icon && (
              <span className="grid size-11 place-items-center rounded-md bg-tint-soft text-primary-soft">
                <Icon name={props.icon} className="size-[22px]" />
              </span>
            )}
            <h2
              id={`${id}-title`}
              ref={props.headingRef}
              tabIndex={props.headingRef ? -1 : undefined}
              className={cx("font-display text-heading focus:outline-none", props.closeButton && "pr-12")}
            >
              {props.title}
            </h2>
            {props.description && (
              <p id={`${id}-description`} className="text-base text-ink-soft">
                {props.description}
              </p>
            )}
            {props.children}
            {props.actions && <DialogFoot>{props.actions}</DialogFoot>}
          </div>
          {editing && (
            <DiscardQuestion open={out.asking} body={props.editor?.discard} onKeep={out.keep} onDiscard={out.discard} />
          )}
        </BackOut>
      )}
    </dialog>
  );
}

/**
 * A dialog's foot: Cancel, then the primary button, at the right. A
 * `sticky` one stays in view while a tall dialog's body scrolls, and on
 * phones its buttons share the width.
 */
export function DialogFoot(props: { sticky?: boolean; children: ReactNode }) {
  return (
    <div
      className={[
        "flex flex-wrap items-center justify-end gap-3",
        props.sticky &&
          "dialog-save sticky -bottom-6 z-[1] -mx-6 -mb-6 border-t border-line bg-raised px-6 pt-4 pb-6 max-[480px]:*:flex-1",
      ]
        .filter(Boolean)
        .join(" ")}
    >
      {props.children}
    </div>
  );
}

/** Cancel, in a dialog: backs out of it, asking first if it has changes; while it saves, it waits. */
export function DialogCancel(props: { children: ReactNode; kind?: "quiet" | "secondary"; className?: string }) {
  const out = use(BackOut);
  return (
    <Button
      kind={props.kind ?? "quiet"}
      className={props.className}
      disabled={out?.saving}
      onClick={() => out?.backOut()}
    >
      {props.children}
    </Button>
  );
}
