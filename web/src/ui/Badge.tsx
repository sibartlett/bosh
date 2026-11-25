import type { ReactNode } from "react";
import { cx } from "./cx";

/** A badge's kind (DESIGN.md#badges-and-pills): a count, a count needing someone, or a state. */
export type BadgeTone = "count" | "danger" | "state";

const tones: Record<BadgeTone, string> = {
  count: "bg-spring-soft text-on-spring",
  danger: "bg-danger text-paper",
  state: "bg-well text-ink-soft",
};

/** A small label with full corners: counts, states, "Best match". */
export function Badge({ tone = "state", className, children }: { tone?: BadgeTone; className?: string; children: ReactNode }) {
  return (
    <span className={cx("inline-flex items-center rounded-full px-2 py-0.5 text-2xs font-bold leading-4", tones[tone], className)}>
      {children}
    </span>
  );
}
