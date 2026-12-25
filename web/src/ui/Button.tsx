// Buttons (DESIGN.md#buttons): one main action per form or empty state,
// the light one on art, outlined ones beside, quiet ones in rows, danger
// after a question (filled for the one final confirmation in a dialog),
// and round ones holding only an icon.
import { useState, type ButtonHTMLAttributes, type ReactNode, type Ref } from "react";
import { cx } from "./cx";
import { Icon, type IconName } from "./Icon";
import { Spinner } from "./Spinner";

export type ButtonKind = "primary" | "art" | "secondary" | "quiet" | "quiet-danger" | "danger" | "danger-fill";

const kinds: Record<ButtonKind, string> = {
  primary: "rounded-full bg-primary px-5 text-on-night hover:bg-primary-hover",
  art: "rounded-full bg-spring-soft px-5 text-on-spring hover:bg-spring",
  secondary: "rounded-md border border-line-control px-4 text-ink hover:bg-well",
  quiet: "rounded-md px-2 text-ink-soft hover:text-ink",
  // Undoing something, beside the buttons that keep it: red, without a box.
  "quiet-danger": "rounded-md px-2 text-danger hover:underline",
  danger: "rounded-md border border-danger px-4 text-danger hover:bg-danger-soft",
  // The one final confirmation inside a dialog that replaces or removes for good.
  "danger-fill":
    "rounded-md bg-danger px-4 text-paper hover:bg-[color-mix(in_srgb,var(--color-danger)_86%,var(--color-ink))]",
};

/** How a button looks while it's off, whether it has focus (`aria-disabled`) or not (`disabled`). */
export const offLook =
  "disabled:cursor-default disabled:opacity-60 aria-disabled:cursor-default aria-disabled:opacity-60";

/** A button's look, for a link that acts as one. */
export function buttonClass(kind: ButtonKind = "secondary", className?: string): string {
  return cx(
    "inline-flex min-h-11 cursor-pointer items-center justify-center gap-2 text-sm font-semibold no-underline transition-colors duration-150",
    offLook,
    kinds[kind],
    className,
  );
}

type ButtonProps = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "children"> & {
  kind?: ButtonKind;
  icon?: IconName;
  /**
   * While it works: what it's doing ("Signing in…"), said in its place
   * beside a spinner. It can't be pressed, and keeps focus.
   */
  busy?: string | false;
  ref?: Ref<HTMLButtonElement>;
  children: ReactNode;
};

type BareButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & {
  /** Off while it works: focus can reach it, wherever it was. */
  busy?: boolean;
  ref?: Ref<HTMLButtonElement>;
};

/**
 * A button without a look, for one drawn by its own class: use it for any
 * that can go off while it has focus (`type="button"` unless it says it
 * submits). Off, whether `busy` or `disabled`, it's a real `disabled` only
 * while it isn't what has focus: a browser drops focus from one that is, and
 * a keyboard loses its place.
 */
export function BareButton({ busy, disabled, type = "button", onClick, onFocus, onBlur, ...rest }: BareButtonProps) {
  const [focused, setFocused] = useState(false);
  const off = !!busy || !!disabled;
  const focusable = !!busy || focused;
  return (
    <button
      {...rest}
      type={type}
      disabled={off && !focusable}
      aria-disabled={(off && focusable) || rest["aria-disabled"]}
      aria-busy={busy ? true : rest["aria-busy"]}
      onFocus={(event) => {
        setFocused(true);
        onFocus?.(event);
      }}
      onBlur={(event) => {
        // Leaving the window, it keeps its place for when the person is back.
        if (document.activeElement !== event.currentTarget) setFocused(false);
        onBlur?.(event);
      }}
      onClick={(event) => {
        if (!off) return onClick?.(event);
        // As a disabled one: nothing hears of it, and the form isn't sent, by Enter in a field either.
        event.preventDefault();
        event.stopPropagation();
      }}
    />
  );
}

/** A button with a look, and what it says while it works. */
export function Button({ kind = "secondary", icon, busy, className, children, ...rest }: ButtonProps) {
  return (
    <BareButton {...rest} busy={!!busy} className={buttonClass(kind, className)}>
      {busy ? <Spinner /> : icon && <Icon name={icon} className="size-5" />}
      {busy || children}
    </BareButton>
  );
}

type IconButtonProps = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "children" | "aria-label" | "title"> & {
  icon: IconName;
  /** Its name, for screen readers and as its tooltip. */
  label: string;
  size?: "sm" | "md" | "lg";
  /** Over a picture or the player, where the page is night. */
  onNight?: boolean;
  ref?: Ref<HTMLButtonElement>;
};

const sizes = { sm: "size-8", md: "size-10", lg: "size-11" };

/** A round button holding only a drawn icon (32–44px; 44px to a finger), named and titled. */
export function IconButton({ icon, label, size = "md", onNight, className, ...rest }: IconButtonProps) {
  return (
    <BareButton
      {...rest}
      aria-label={label}
      title={label}
      className={cx(
        "tap-room inline-flex shrink-0 cursor-pointer items-center justify-center rounded-full transition-colors duration-150",
        offLook,
        onNight ? "text-on-night hover:bg-night-raised" : "text-ink-soft hover:bg-well hover:text-ink",
        sizes[size],
        className,
      )}
    >
      <Icon name={icon} className={size === "sm" ? "size-5" : "size-6"} />
    </BareButton>
  );
}
