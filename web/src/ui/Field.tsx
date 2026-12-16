// Form fields (DESIGN.md#form-fields-and-errors): a visible label above
// every field, a hint under it, and an error beside it, linked to the
// field, when it failed.
import { useId, useState, type FormEvent, type InputHTMLAttributes, type ReactNode, type Ref } from "react";
import { useTranslation } from "react-i18next";
import { cx } from "./cx";
import { Icon } from "./Icon";

/** What a field's own control takes, to be labelled and described. */
export type ControlProps = {
  id: string;
  "aria-describedby"?: string;
  "aria-invalid"?: true;
  className: string;
};

type FieldProps = Omit<InputHTMLAttributes<HTMLInputElement>, "id" | "children"> & {
  label: string;
  /** Its text box, to be focused. */
  ref?: Ref<HTMLInputElement>;
  hint?: ReactNode;
  /** What's wrong with it, in the server's words. */
  error?: string;
  /** Marked as wrong, where what's wrong is said elsewhere (a notice above the form). */
  invalid?: boolean;
  /** What else describes it: the ids of a notice that's about it. */
  describedBy?: string;
  /** Another control than a text box (a select), given what labels it. */
  children?: (control: ControlProps) => ReactNode;
  className?: string;
};

/** The look of a field's control: 48px, `line-control` on `raised`, `danger` when it failed. */
export const controlClass =
  "block h-12 w-full rounded-sm border border-line-control bg-raised px-3 text-md text-ink aria-invalid:border-danger";

/** A labelled field, with its hint and its error. Required unless it says otherwise. */
export function Field({
  label,
  hint,
  error,
  invalid,
  describedBy,
  children,
  className,
  required = true,
  type = "text",
  ...input
}: FieldProps) {
  const id = useId();
  const { t } = useTranslation("ui");
  const [shown, setShown] = useState(false);
  const described =
    [hint ? `${id}-hint` : null, describedBy ?? null, error ? `${id}-error` : null].filter(Boolean).join(" ") ||
    undefined;
  const control: ControlProps = {
    id,
    "aria-describedby": described,
    "aria-invalid": error || invalid ? true : undefined,
    className: controlClass,
  };
  const password = type === "password";
  return (
    <div className={cx("flex flex-col gap-1.5", className)}>
      <label htmlFor={id} className="text-sm font-semibold text-ink-soft">
        {label}
      </label>
      {children ? (
        children(control)
      ) : (
        <span className="relative block">
          <input
            {...input}
            {...control}
            className={cx(controlClass, password && "pr-16")}
            type={password && shown ? "text" : type}
            required={required}
          />
          {password && (
            <button
              type="button"
              className="absolute inset-y-1 right-1 cursor-pointer rounded-sm px-3 text-sm font-semibold text-ink-soft hover:text-ink pointer-coarse:inset-y-0 pointer-coarse:min-w-[44px]"
              aria-pressed={shown}
              aria-label={t(shown ? "field.hideLabel" : "field.showLabel", { label })}
              onClick={() => setShown(!shown)}
            >
              {shown ? t("field.hide") : t("field.show")}
            </button>
          )}
        </span>
      )}
      {hint && (
        <span id={`${id}-hint`} className="text-sm text-muted">
          {hint}
        </span>
      )}
      {error && (
        <span id={`${id}-error`} className="flex items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {error}
        </span>
      )}
    </div>
  );
}

/** A form's fields, by name, as text; the form isn't sent the browser's way. */
export function fieldsOf(event: FormEvent<HTMLFormElement>): Record<string, string> {
  event.preventDefault();
  return Object.fromEntries([...new FormData(event.currentTarget)].map(([k, v]) => [k, String(v)]));
}
