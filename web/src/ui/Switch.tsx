import { useId, type ReactNode } from "react";
import { cx } from "./cx";

/** A setting that's on or off (DESIGN.md#form-fields-and-errors): its label, a hint, and the switch. */
export function Switch(props: {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  hint?: ReactNode;
  /** Its name for screen readers, where the label alone says too little ("Show Movies" for "Show"). */
  name?: string;
  /** Its label's look, where the default would outweigh what's beside it. */
  labelClass?: string;
  disabled?: boolean;
  className?: string;
}) {
  const id = useId();
  return (
    <div className={cx("flex items-center justify-between gap-4", props.className)}>
      <span className="flex flex-col gap-0.5">
        <span id={`${id}-label`} className={cx("text-md text-ink", props.labelClass)}>
          {props.label}
        </span>
        {props.hint && (
          <span id={`${id}-hint`} className="text-sm text-muted">
            {props.hint}
          </span>
        )}
      </span>
      <button
        type="button"
        role="switch"
        aria-checked={props.checked}
        aria-labelledby={props.name ? undefined : `${id}-label`}
        aria-label={props.name}
        aria-describedby={props.hint ? `${id}-hint` : undefined}
        disabled={props.disabled}
        onClick={() => props.onChange(!props.checked)}
        className={cx(
          "relative inline-flex h-7 w-12 shrink-0 cursor-pointer items-center rounded-full border transition-colors duration-150 disabled:cursor-default disabled:opacity-60",
          props.checked ? "border-primary bg-primary" : "border-line-control bg-well",
        )}
      >
        <span
          aria-hidden="true"
          className={cx(
            "absolute size-5 rounded-full shadow-xs transition-transform duration-150",
            props.checked ? "translate-x-6 bg-on-night" : "translate-x-1 bg-line-control",
          )}
        />
      </button>
    </div>
  );
}
