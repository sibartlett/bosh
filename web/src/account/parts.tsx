// What Account's pages share: an area's heading with the way back on
// phones, a segmented choice, and a dialog held open while its call is pending.
import { useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { cx, Icon } from "../ui";

/** An area's heading and its line, with the way back to the list on phones (or to `back`). */
export function AccountHead(props: { title: string; line?: ReactNode; back?: { to: string; label: string } }) {
  const { t } = useTranslation("account");
  const back = props.back ?? { to: "/account", label: t("title") };
  return (
    <header className="flex flex-col gap-2">
      <Link
        to={back.to}
        className={cx(
          "inline-flex min-h-11 items-center gap-1 self-start text-sm font-semibold text-ink-soft no-underline hover:text-ink",
          !props.back && "wide:hidden",
        )}
      >
        <Icon name="left" className="size-5" />
        {back.label}
      </Link>
      <h1 tabIndex={-1} className="font-display text-heading focus:outline-none">
        {props.title}
      </h1>
      {props.line && <p className="max-w-[44rem] text-base text-ink-soft">{props.line}</p>}
    </header>
  );
}

/** Two to four short choices (DESIGN.md#form-fields-and-errors): radios on a `well` track, the chosen one raised. */
export function Segmented<T extends string>(props: {
  legend: string;
  /** The legend for screen readers only, where what's around it says it. */
  quietLegend?: boolean;
  value: T;
  /** Each choice's label, and, where the label is short ("24 hours"), what it says in full to screen readers. */
  choices: { value: T; label: string; spoken?: string; disabled?: boolean }[];
  onChange: (value: T) => void;
}) {
  const name = useId();
  return (
    <fieldset className="flex flex-col gap-1.5">
      <legend className={props.quietLegend ? "sr-only" : "mb-1.5 text-sm font-semibold text-ink-soft"}>
        {props.legend}
      </legend>
      <div className="grid max-w-full auto-cols-fr grid-flow-col self-start rounded-md bg-well p-0.5 max-sm:w-full">
        {props.choices.map((choice) => (
          <label
            key={choice.value}
            className={cx(
              "relative flex min-h-10 cursor-pointer items-center justify-center rounded-sm border px-4 py-1 text-center text-sm font-semibold max-sm:px-2 pointer-coarse:min-h-11",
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

/**
 * A dialog's close while its call is pending: once sent, it happens, so
 * the dialog waits for the answer. If the browser shut it all the same
 * (a second Escape), it's shown again (`key`), so the answer, or what went
 * wrong, is seen.
 */
export function useHeldOpen(busy: boolean, close: () => void): { key: number; onClose: () => void } {
  const [shown, setShown] = useState(0);
  return {
    key: shown,
    onClose: () => {
      if (!busy) close();
      // Escape alone leaves it open; only a dialog the browser really shut comes back.
      else
        requestAnimationFrame(() => {
          if (!document.querySelector("dialog[open]")) setShown((n) => n + 1);
        });
    },
  };
}
