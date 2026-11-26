// Dialogs (DESIGN.md#menus-and-dialogs): a modal `<dialog>` for questions
// and editors, with a heading, a line saying what will happen, the action
// named for what it does, and Cancel. The browser traps focus inside it,
// closes it on Escape, and gives focus back when it closes.
import { useEffect, useId, useRef, type ReactNode, type Ref } from "react";
import { cx } from "./cx";
import { Icon, type IconName } from "./Icon";

export function Dialog(props: {
  open: boolean;
  /** Escape, Cancel, or whatever else closes it. */
  onClose: () => void;
  title: string;
  /** What will happen. */
  description?: ReactNode;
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
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const id = useId();
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (props.open && !element.open) {
      // jsdom has no showModal.
      if (typeof element.showModal === "function") element.showModal();
      else element.setAttribute("open", "");
    } else if (!props.open && element.open) {
      if (typeof element.close === "function") element.close();
      else element.removeAttribute("open");
    }
  }, [props.open]);
  return (
    <dialog
      ref={dialog}
      aria-labelledby={`${id}-title`}
      aria-describedby={props.description ? `${id}-description` : undefined}
      onClose={(event) => {
        // Closed by the browser itself (a second Escape): the page hears it.
        // Not a close the page asked for, heard after it opened it again.
        if (props.open && !event.currentTarget.open) props.onClose();
      }}
      onCancel={(event) => {
        // Escape: the page decides, by `open`.
        event.preventDefault();
        props.onClose();
      }}
      className={cx(
        "m-auto rounded-lg border border-line bg-raised p-6 text-ink shadow-lg backdrop:bg-night/50",
        props.narrow ? "w-[min(26rem,calc(100vw-32px))]" : "w-[min(32rem,calc(100vw-32px))]",
        props.className,
      )}
    >
      {props.open && (
        <div className="flex flex-col gap-4">
          {props.icon && (
            <span className="grid size-11 place-items-center rounded-md bg-tint-soft text-primary-soft">
              <Icon name={props.icon} className="size-[22px]" />
            </span>
          )}
          <h2
            id={`${id}-title`}
            ref={props.headingRef}
            tabIndex={props.headingRef ? -1 : undefined}
            className="font-display text-heading focus:outline-none"
          >
            {props.title}
          </h2>
          {props.description && (
            <p id={`${id}-description`} className="text-base text-ink-soft">
              {props.description}
            </p>
          )}
          {props.children}
          {props.actions && <div className="flex flex-wrap justify-end gap-3">{props.actions}</div>}
        </div>
      )}
    </dialog>
  );
}
