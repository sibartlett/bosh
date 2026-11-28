// The recording mark (DESIGN.md#color, "Recording"): a red 8px dot, filled
// while it records and a ring when it's to come, always with words beside
// it. Never a fill, a problem or a button.
import type { ReactNode } from "react";

export function RecordMark(props: { now: boolean; children: ReactNode; className?: string }) {
  return (
    <span className={["lv-rec", props.now ? "is-now" : "is-due", props.className].filter(Boolean).join(" ")}>
      <i aria-hidden="true" />
      {props.children}
    </span>
  );
}

/** The dot alone, where the words are said beside it already (a guide cell's name says them). */
export function RecordDot(props: { now: boolean }) {
  return <i className={props.now ? "lv-dot is-now" : "lv-dot is-due"} aria-hidden="true" />;
}
