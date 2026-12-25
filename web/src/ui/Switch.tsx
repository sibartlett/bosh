import { useId, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { BareButton } from "./Button";
import { cx } from "./cx";
import { Icon } from "./Icon";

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
  /** Held where it is (DESIGN.md#who-may-download-where): grayed, with a lock after its label, so it never reads as one simply off. */
  held?: boolean;
  className?: string;
}) {
  const { t } = useTranslation("ui");
  const id = useId();
  return (
    <div className={cx("flex items-center justify-between gap-4", props.className)}>
      <span className="flex flex-col gap-0.5">
        <span id={`${id}-label`} className={cx("text-md text-ink", props.held && "text-ink-soft", props.labelClass)}>
          {props.label}
          {props.held && (
            <>
              <Icon name="lock" className="ml-1.5 inline-block size-4 align-[-2px] text-muted" />
              <span className="sr-only">{t("switch.held")}</span>
            </>
          )}
        </span>
        {props.hint && (
          <span id={`${id}-hint`} className="text-sm text-muted">
            {props.hint}
          </span>
        )}
      </span>
      <BareButton
        role="switch"
        aria-checked={props.checked}
        aria-labelledby={props.name ? undefined : `${id}-label`}
        aria-label={props.name}
        aria-describedby={props.hint ? `${id}-hint` : undefined}
        disabled={props.disabled || props.held}
        onClick={() => props.onChange(!props.checked)}
        className={cx(
          "relative inline-flex h-7 w-12 shrink-0 cursor-pointer items-center rounded-full border transition-colors duration-150 disabled:cursor-default disabled:opacity-60 aria-disabled:cursor-default aria-disabled:opacity-60",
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
      </BareButton>
    </div>
  );
}
