import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { IconButton } from "./Button";
import { controlClass } from "./Field";
import { cx } from "./cx";
import { pressSubmit } from "./pressSubmit";

/** How many decimal places a number is written with, exponents too. */
function decimals(n: number): number {
  const [digits = "", exponent = "0"] = String(n).toLowerCase().split("e");
  return Math.max(0, (digits.split(".")[1] ?? "").length - Number(exponent));
}

/** The step nearest `n`, counted from `min`, without the float's noise. */
function nearestStep(n: number, min: number, step: number): number {
  if (!(step > 0)) return n;
  const places = Math.min(100, Math.max(decimals(step), decimals(min)));
  return Number((min + Math.round((n - min) / step) * step).toFixed(places));
}

/**
 * A number with − and + (DESIGN.md#form-fields-and-errors), for limits,
 * the same in setup and Settings. Typing works too; what's typed is kept
 * within `min` and `max` once the field is left.
 */
export function NumberStepper(props: {
  label: string;
  value: number;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  hint?: ReactNode;
  disabled?: boolean;
  className?: string;
  /** Changed when what was set didn't hold (its save failed): the field
   * shows `value` again, keeping focus where it is. */
  revision?: number;
  /** `onChange` hears each number as it's typed, held to what's allowed, so a dialog knows of the change before the field is left. */
  asTyped?: boolean;
}) {
  const id = useId();
  const { t } = useTranslation("ui");
  const { min = 0, max = Number.MAX_SAFE_INTEGER, step = 1 } = props;
  const [typed, setTyped] = useState(String(props.value));
  /** What was typed has been told as this; the field keeps what's typed till it's left. */
  const told = useRef<number | null>(null);
  /** The value before any of it was typed, for a field emptied again. */
  const before = useRef<number | null>(null);
  useEffect(() => {
    if (props.value === told.current) return;
    before.current = null;
    setTyped(String(props.value));
  }, [props.value, props.revision]);
  const within = (n: number) => Math.min(max, Math.max(min, n));
  const set = (n: number) => {
    const next = within(n);
    told.current = before.current = null;
    setTyped(String(next));
    if (next !== props.value) props.onChange(next);
  };
  /** What `text` says, at the nearest step; null when it isn't a number. */
  const read = (text: string) => {
    const n = Number(text);
    return text.trim() === "" || !Number.isFinite(n) ? null : nearestStep(n, min, step);
  };
  const commit = () => {
    const n = read(typed);
    if (n !== null) return set(n);
    told.current = before.current = null;
    setTyped(String(props.value));
  };
  const type = (text: string) => {
    setTyped(text);
    if (!props.asTyped) return;
    before.current ??= props.value;
    const n = read(text);
    told.current = n === null ? before.current : within(n);
    if (told.current !== props.value) props.onChange(told.current);
  };
  return (
    <div className={cx("flex flex-col gap-1.5", props.className)}>
      <label htmlFor={id} className="text-sm font-semibold text-ink-soft">
        {props.label}
      </label>
      <span className="flex items-center gap-2">
        <IconButton
          icon="minus"
          label={t("stepper.fewer", { label: props.label })}
          disabled={props.disabled || props.value <= min}
          onClick={() => set(nearestStep(props.value - step, min, step))}
          className="border border-line-control"
        />
        <input
          id={id}
          type="number"
          inputMode={Number.isInteger(step) && Number.isInteger(min) ? "numeric" : "decimal"}
          min={min}
          max={max}
          step={step}
          value={typed}
          disabled={props.disabled}
          aria-describedby={props.hint ? `${id}-hint` : undefined}
          onChange={(e) => type(e.target.value)}
          onBlur={commit}
          onKeyDown={(e) => {
            // Enter submits the form before the field is left: what's typed
            // is set first, and the form submitted once it has it.
            if (e.key !== "Enter" || !e.currentTarget.form) return;
            e.preventDefault();
            const form = e.currentTarget.form;
            commit();
            setTimeout(() => pressSubmit(form));
          }}
          className={cx(controlClass, "w-22 max-w-22 text-center tabular-nums")}
        />
        <IconButton
          icon="plus"
          label={t("stepper.more", { label: props.label })}
          disabled={props.disabled || props.value >= max}
          onClick={() => set(nearestStep(props.value + step, min, step))}
          className="border border-line-control"
        />
      </span>
      {props.hint && (
        <span id={`${id}-hint`} className="text-sm text-muted">
          {props.hint}
        </span>
      )}
    </div>
  );
}
