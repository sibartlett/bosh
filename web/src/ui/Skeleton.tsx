import { cx } from "./cx";

/**
 * A bone of a skeleton (DESIGN.md#empty-loading-error-and-offline): a shape
 * of what's coming, shimmering (still under "reduce motion"). Sized and
 * shaped by `className`; hidden from screen readers, which hear the page's
 * own `aria-busy`.
 */
export function Skeleton({ className }: { className?: string }) {
  return (
    <span
      aria-hidden="true"
      data-skeleton=""
      className={cx(
        "block animate-shimmer rounded-sm bg-linear-to-r from-well via-sunken to-well bg-size-[200%_100%] motion-reduce:animate-none",
        className,
      )}
    />
  );
}
