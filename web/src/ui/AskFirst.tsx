// A question before what can't be undone (DESIGN.md#menus-and-dialogs):
// a heading, what will happen, Cancel, which has focus, and the action,
// named for what it does. Drawn while it's asked: the caller draws it
// only then, and gives focus back to what opened it once it's gone.
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "./Button";
import { Dialog } from "./Dialog";
import { DialogFoot } from "./DialogFoot";
import { asError, Problem } from "./Notice";

export function AskFirst(props: {
  title: string;
  children: ReactNode;
  confirm: string;
  /** Prefer another action when confirming would not solve the problem. */
  preferred?: { label: string; run: () => void };
  busy?: string | false;
  error?: unknown;
  /** The action's look: filled danger, unless it can be undone (Disable, Make an administrator). */
  kind?: "primary";
  /** Nothing's left to confirm (what it'd do can't be done now): only the way out. */
  over?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation("ui");
  // The safe choice has focus once the dialog is open (its own effect
  // opens it, before this one runs).
  const cancel = useRef<HTMLButtonElement>(null);
  // Once it's sent, it happens: Cancel and Escape wait for the answer. If
  // the browser shut the dialog all the same (a second Escape), it's shown
  // again, so the answer, or what went wrong, is seen.
  const box = useRef<HTMLDivElement>(null);
  const [shown, setShown] = useState(0);
  const body = useId();
  // And again once an answer comes back, when Cancel can be pressed again, or once the action has gone.
  useEffect(() => {
    if (!props.busy) cancel.current?.focus();
  }, [shown, props.busy, props.over]);
  const close = () => {
    if (!props.busy) {
      props.onCancel();
      return;
    }
    requestAnimationFrame(() => {
      if (box.current?.querySelector("dialog")?.open === false) setShown((n) => n + 1);
    });
  };
  return (
    <div ref={box} className="contents">
      <Dialog key={shown} open onClose={close} title={props.title} describedBy={body}>
        <div id={body} className="flex flex-col gap-2 text-base text-ink-soft">
          {props.children}
        </div>
        {props.error != null && <Problem error={asError(props.error)} />}
        <DialogFoot
          cancel={props.over ? t("ask.close") : t("ask.cancel")}
          cancelRef={cancel}
          onCancel={close}
          waits={!!props.busy}
        >
          {!props.over && (
            <Button
              kind={props.preferred ? "secondary" : (props.kind ?? "danger-fill")}
              busy={props.busy}
              onClick={props.onConfirm}
            >
              {props.confirm}
            </Button>
          )}
          {!props.over && props.preferred && (
            <Button kind="primary" disabled={!!props.busy} onClick={props.preferred.run}>
              {props.preferred.label}
            </Button>
          )}
        </DialogFoot>
      </Dialog>
    </div>
  );
}
