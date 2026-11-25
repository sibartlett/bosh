import { cx } from "./cx";

/**
 * The one spinner (DESIGN.md#motion): a ring turning once a second, still
 * under "reduce motion". Decorative: the words beside it say what's
 * happening.
 */
export function Spinner({ className }: { className?: string }) {
  return (
    <svg
      className={cx("size-5 shrink-0 animate-spin motion-reduce:animate-none", className)}
      viewBox="0 0 24 24"
      aria-hidden="true"
      focusable="false"
      data-spinner=""
    >
      <circle cx="12" cy="12" r="9" fill="none" stroke="currentColor" strokeOpacity="0.25" strokeWidth="2.5" />
      <path d="M21 12a9 9 0 0 0-9-9" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" />
    </svg>
  );
}
