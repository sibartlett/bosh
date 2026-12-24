// What an action just did, said on a status line by the page's actions,
// with Undo when it can be taken back ("Marked as watched. Undo";
// DESIGN.md#mapping-to-the-stack). A line drawn before anything is said in
// it is heard by screen readers when something is.
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { cx } from "./cx";

/** What's said, and how to take it back. */
export interface Note {
  text: string;
  undo?: () => void;
}

export function UndoNote(props: {
  /** The line's look, where it sits (`work-note`, `cl-note`…). */
  className: string;
  note: Note | null | undefined;
  /** Undo's look: a link's, unless given. */
  undoClassName?: string;
  /** After Undo: another way on (Arrange the rows). */
  children?: ReactNode;
}) {
  const { t } = useTranslation("ui");
  const { note } = props;
  return (
    <p className={cx("status-line", props.className)} role="status">
      {note?.text}
      {note?.undo && (
        <button type="button" className={props.undoClassName ?? "link-button"} onClick={note.undo}>
          {t("undo")}
        </button>
      )}
      {props.children}
    </p>
  );
}
