// What a later phase adds, drawn where it will go
// (DESIGN.md#later-phases-on-todays-pages): a dashed box with a clock
// saying what comes and when, or a phase pill beside a heading.
import type { ReactNode } from "react";
import { cx } from "./cx";
import { Icon } from "./Icon";

/** What a later phase brings, where it will go: a dashed box with a clock, at most `width` wide. */
export function LaterBox({ children, width = "max-w-[62ch]" }: { children: ReactNode; width?: string }) {
  return (
    <div
      className={cx(
        "flex items-start gap-3 rounded-md border border-dashed border-line-strong p-4 text-base text-muted",
        width,
      )}
    >
      <Icon name="clock" className="mt-0.5 size-5 shrink-0" />
      <p>{children}</p>
    </div>
  );
}

/** A later phase's pill beside a section's heading: "Later", "Phase 1d". */
export function PhasePill({ children }: { children: ReactNode }) {
  return (
    <span className="inline-flex items-center gap-1 rounded-full border border-dashed border-line-strong px-2.5 py-0.5 text-xs font-medium text-muted">
      <Icon name="clock" className="size-3.5" />
      {children}
    </span>
  );
}
