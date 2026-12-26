// A choice ticked or not, with a line saying what it means
// (DESIGN.md#form-fields-and-errors): "Sign out everywhere else", and
// unlinking's "Also sign out the browsers it signed in".
import { useId, type ReactNode } from "react";
import { cx } from "./cx";
import { useOff } from "./off";

export function CheckRow(props: {
  label: ReactNode;
  hint: ReactNode;
  checked: boolean;
  onChange: (checked: boolean) => void;
  /** Sent as it is: it stays so until it's answered. */
  off?: boolean;
  className?: string;
}) {
  const hint = useId();
  const { "aria-disabled": ariaOff, ...focus } = useOff<HTMLInputElement>(!!props.off, {});
  return (
    <label className={cx("flex cursor-pointer items-start gap-3 rounded-md bg-sunken px-4 py-3.5", props.className)}>
      <input
        {...focus}
        type="checkbox"
        aria-disabled={ariaOff}
        checked={props.checked}
        onChange={(event) => !props.off && props.onChange(event.target.checked)}
        aria-describedby={hint}
        className="mt-0.5 size-5 shrink-0 accent-primary"
      />
      <span className="flex flex-col gap-0.5">
        <strong className="font-medium">{props.label}</strong>
        <small id={hint} className="text-sm leading-snug text-ink-soft">
          {props.hint}
        </small>
      </span>
    </label>
  );
}

/** Text as it's typed or given (a login, an address): monospaced, wrapping anywhere; for `Trans`. */
export const mono = <span className="font-mono [overflow-wrap:anywhere]" />;
