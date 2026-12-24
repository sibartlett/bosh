import type { ReactNode } from "react";
import { cx } from "./cx";

/**
 * A badge's kind (DESIGN.md#badges-and-pills): a count, a count needing
 * someone, or a state, plain or on a tint; a state with its dot, on (`ok`),
 * away, or failed (`bad`).
 */
export type BadgeTone = "count" | "danger" | "state" | "tint" | "tint-soft" | "ok" | "away" | "bad" | "caution";

const tones: Record<BadgeTone, string> = {
  count: "bg-spring-soft text-on-spring",
  danger: "bg-danger text-paper",
  state: "bg-well text-ink-soft",
  tint: "bg-tint text-primary-strong",
  "tint-soft": "bg-tint-soft text-primary-strong",
  ok: "bg-tint-soft text-primary-strong",
  away: "bg-well text-ink-soft",
  bad: "bg-danger-soft text-danger",
  caution: "bg-caution-soft text-caution",
};

const dotted = "gap-1.5 before:size-1.5 before:rounded-full before:bg-current before:content-['']";

/** A small label with full corners: counts, states, "Best match". */
export function Badge({
  tone = "state",
  className,
  children,
}: {
  tone?: BadgeTone;
  className?: string;
  children: ReactNode;
}) {
  return (
    <span
      className={cx(
        "inline-flex items-center rounded-full px-2 py-0.5 text-2xs leading-4 font-bold",
        tones[tone],
        (tone === "ok" || tone === "away" || tone === "bad" || tone === "caution") && dotted,
        className,
      )}
    >
      {children}
    </span>
  );
}
