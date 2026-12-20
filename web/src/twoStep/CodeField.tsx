// A one-time code field (DESIGN.md#a-one-time-code-field): a visible
// label naming where the code comes from, mono and sized to the code. One
// that takes only the app's code is numeric and formatted as it's typed
// ("123 456", a pasted dash dropped); one that takes a recovery code too is
// left as typed, so a recovery code's letters and dashes go in whole.
// Read-only on `well`, and emptied, while a lock holds.
import type { Ref } from "react";
import { cx, Field } from "../ui";
import { spacedCode } from "./data";

/** The look of the app's code: 32px mono, 64px tall, sized to "000 000". */
const DIGITS =
  "[&_input]:h-16 [&_input]:w-[calc(11ch+2rem)] [&_input]:max-w-full [&_input]:px-4 [&_input]:font-mono [&_input]:text-[32px]! [&_input]:tracking-[0.06em] [&_input]:tabular-nums";

/** A recovery code is longer ("7k2m-q9xd-4hpt-3vwr"): mono, sized to it, smaller. */
const MIXED =
  "[&_input]:h-14 [&_input]:w-[calc(20ch+2rem)] [&_input]:max-w-full [&_input]:px-4 [&_input]:font-mono [&_input]:text-xl! [&_input]:tracking-[0.04em]";

export function CodeField(props: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  /** Only the app's six digits: numeric, and formatted as typed. */
  digits?: boolean;
  hint?: string;
  error?: string;
  /** Too many wrong codes: emptied and read-only until the wait is over. */
  locked?: boolean;
  /** Checking: read-only. */
  busy?: boolean;
  describedBy?: string;
  autoFocus?: boolean;
  ref?: Ref<HTMLInputElement>;
  name?: string;
  /** Where a TV's remote starts on the page (`data-page-start`). */
  pageStart?: boolean;
}) {
  const digits = props.digits === true;
  return (
    <Field
      ref={props.ref}
      label={props.label}
      name={props.name ?? "code"}
      hint={props.error ? undefined : props.hint}
      error={props.error}
      describedBy={props.describedBy}
      autoFocus={props.autoFocus}
      data-page-start={props.pageStart ? "" : undefined}
      autoComplete="one-time-code"
      spellCheck={false}
      autoCapitalize="none"
      autoCorrect="off"
      inputMode={digits ? "numeric" : undefined}
      maxLength={digits ? 7 : 24}
      placeholder={digits ? "000 000" : undefined}
      readOnly={props.locked || props.busy}
      value={props.locked ? "" : props.value}
      onChange={(event) => props.onChange(digits ? spacedCode(event.target.value) : event.target.value)}
      className={cx(
        digits ? DIGITS : MIXED,
        "[&_input]:placeholder:text-faint [&_input]:placeholder:opacity-100 [&_input]:read-only:bg-well",
      )}
    />
  );
}
