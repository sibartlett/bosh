// A radio without a look, for one drawn by its own class: use it for any
// that can go off while it has focus, as one saved as it's chosen does.
import type { InputHTMLAttributes } from "react";
import { cx } from "./cx";
import { useOff } from "./off";

/** Off (`disabled`), it keeps the focus it has, and choosing it does nothing. */
export function BareRadio({
  disabled,
  onChange,
  onFocus,
  onBlur,
  className,
  ...rest
}: Omit<InputHTMLAttributes<HTMLInputElement>, "type">) {
  const off = useOff(!!disabled, { onFocus, onBlur });
  return (
    <input
      {...rest}
      {...off}
      type="radio"
      className={cx("aria-disabled:cursor-default aria-disabled:opacity-60", className)}
      onChange={(event) => {
        if (!disabled) onChange?.(event);
      }}
    />
  );
}
