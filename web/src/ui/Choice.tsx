// A `.choice` (DESIGN.md#signing-in-safely): a fieldset of radios, each a
// label over a line on what it is, the line indented to the label.
import { useId, type ReactNode } from "react";
import { BareRadio } from "./BareRadio";
import { cx } from "./cx";

export type ChoiceOption = { value: string; label: ReactNode; line?: ReactNode; disabled?: boolean };

export function Choice(props: {
  legend: string;
  options: ChoiceOption[];
  value: string;
  onChange: (value: string) => void;
  /** Read-only: shown, not changed (someone else's to choose). */
  disabled?: boolean;
  autoFocus?: boolean;
  describedBy?: string;
  className?: string;
}) {
  const name = useId();
  return (
    <fieldset className={cx("flex min-w-0 flex-col gap-1", props.className)} aria-describedby={props.describedBy}>
      <legend className="mb-1 text-sm font-semibold text-ink-soft">{props.legend}</legend>
      {props.options.map((option) => (
        <label
          key={option.value}
          className={cx(
            "flex min-h-11 items-start gap-3 py-1.5 text-base",
            option.disabled || props.disabled ? "cursor-default" : "cursor-pointer",
          )}
        >
          <BareRadio
            name={name}
            value={option.value}
            className="mt-0.5 size-5 shrink-0 accent-primary aria-disabled:opacity-60"
            checked={props.value === option.value}
            disabled={option.disabled || props.disabled}
            autoFocus={props.autoFocus && props.value === option.value}
            onChange={() => props.onChange(option.value)}
          />
          <span className={cx("flex min-w-0 flex-col gap-0.5", option.disabled && "text-muted")}>
            <span className="font-medium">{option.label}</span>
            {option.line && <small className="text-sm [text-wrap:pretty] text-muted">{option.line}</small>}
          </span>
        </label>
      ))}
    </fieldset>
  );
}
