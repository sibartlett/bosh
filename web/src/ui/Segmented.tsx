// A choice of a few, side by side: Mine or Everyone, a time range.
import { useId } from "react";
import { cx } from "./cx";

/** Two to four short choices (DESIGN.md#form-fields-and-errors): radios on a `well` track, the chosen one raised. */
export function Segmented<T extends string>(props: {
  legend: string;
  /** The legend for screen readers only, where what's around it says it. */
  quietLegend?: boolean;
  /** Allow directional navigation back to the sidebar at the left edge. */
  exitToSidebar?: boolean;
  value: T;
  /** Each choice's label, and, where the label is short ("24 hours"), what it says in full to screen readers. */
  choices: { value: T; label: string; spoken?: string; disabled?: boolean }[];
  onChange: (value: T) => void;
  /** The id of what's wrong with it: the chosen one takes focus as the field in error. */
  errorId?: string;
}) {
  const name = useId();
  return (
    <fieldset data-nav-segments={props.exitToSidebar ? "" : undefined} className="flex flex-col gap-1.5">
      <legend className={props.quietLegend ? "sr-only" : "mb-1.5 text-sm font-semibold text-ink-soft"}>
        {props.legend}
      </legend>
      <div className="grid max-w-full auto-cols-fr grid-flow-col self-start rounded-md bg-well p-0.5 max-sm:w-full">
        {props.choices.map((choice) => (
          <label
            key={choice.value}
            className={cx(
              "relative flex min-h-10 cursor-pointer items-center justify-center rounded-sm border px-4 py-1 text-center text-sm font-semibold max-sm:px-2 pointer-coarse:min-h-[44px]",
              "has-[:focus-visible]:outline-3 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-focus",
              props.value === choice.value
                ? "border-line-control bg-raised text-ink shadow-xs"
                : "border-transparent text-ink-soft hover:text-ink",
              choice.disabled && "cursor-default opacity-50 hover:text-ink-soft",
            )}
          >
            <input
              type="radio"
              name={name}
              value={choice.value}
              checked={props.value === choice.value}
              disabled={choice.disabled}
              aria-label={choice.spoken}
              aria-describedby={props.errorId}
              data-in-error={props.errorId && props.value === choice.value ? "" : undefined}
              onChange={() => props.onChange(choice.value)}
              className="sr-only"
            />
            {choice.label}
          </label>
        ))}
      </div>
    </fieldset>
  );
}
