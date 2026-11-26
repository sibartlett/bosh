// What Account's pages share: an area's heading with the way back on
// phones, a later phase's place (DESIGN.md#later-phases-on-todays-pages),
// a profile's face, and a segmented choice.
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

/** What a later phase brings, where it will go: a dashed box with a clock. */
export function LaterBox({ children }: { children: ReactNode }) {
  return (
    <div className="flex max-w-[62ch] items-start gap-3 rounded-md border border-dashed border-line-strong p-4 text-base text-muted">
      <Icon name="clock" className="mt-0.5 size-5 shrink-0" />
      <p>{children}</p>
    </div>
  );
}

/** A later phase's pill beside a section's heading: "Later", "Phase 1d". */
export function PhasePill({ children }: { children: ReactNode }) {
  return (
    <span className="inline-flex items-center gap-1 rounded-full border border-dashed border-line-strong px-2.5 py-0.5 text-xs font-medium text-muted">
      <Icon name="clock" className="size-3.5" />
      {children}
    </span>
  );
}

const tones = ["bg-profile-sky", "bg-profile-sand", "bg-profile-heather"];

/** A profile's tone, the same wherever its face shows: from its id. */
function toneOf(id: string): string {
  let sum = 0;
  for (const char of id) sum = (sum + char.charCodeAt(0)) % 997;
  return tones[sum % tones.length] ?? "bg-tint";
}

/** A profile's face: its picture, or its initial on its tone. */
export function Avatar({ id, name, picture, size }: { id: string; name: string; picture?: string | null; size: "small" | "mid" | "big" }) {
  const box = size === "big" ? "size-24 text-[40px] shadow-sm" : size === "small" ? "size-[30px] text-[13px] ring-2 ring-paper" : "size-11 text-[19px]";
  if (picture) return <img src={picture} alt="" className={cx("shrink-0 rounded-full object-cover", box)} />;
  return (
    <span aria-hidden="true" className={cx("grid shrink-0 place-items-center rounded-full font-brand font-semibold text-ink italic", toneOf(id), box)}>
      {[...name.trim()][0]?.toUpperCase() ?? "?"}
    </span>
  );
}

/** Two to four short choices (DESIGN.md#form-fields-and-errors): radios on a `well` track, the chosen one raised. */
export function Segmented<T extends string>(props: {
  legend: string;
  /** The legend for screen readers only, where what's around it says it. */
  quietLegend?: boolean;
  value: T;
  choices: { value: T; label: string; disabled?: boolean }[];
  onChange: (value: T) => void;
}) {
  const name = useId();
  return (
    <fieldset className="flex flex-col gap-1.5">
      <legend className={props.quietLegend ? "sr-only" : "mb-1.5 text-sm font-semibold text-ink-soft"}>{props.legend}</legend>
      <div className="grid max-w-full auto-cols-fr grid-flow-col self-start rounded-md bg-well p-0.5 max-sm:w-full">
        {props.choices.map((choice) => (
          <label
            key={choice.value}
            className={cx(
              "relative flex min-h-10 cursor-pointer items-center justify-center rounded-sm border px-4 py-1 text-center text-sm font-semibold pointer-coarse:min-h-11 max-sm:px-2",
              "has-[:focus-visible]:outline-3 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-focus",
              props.value === choice.value ? "border-line-control bg-raised text-ink shadow-xs" : "border-transparent text-ink-soft hover:text-ink",
              choice.disabled && "cursor-default opacity-50 hover:text-ink-soft",
            )}
          >
            <input
              type="radio"
              name={name}
              value={choice.value}
              checked={props.value === choice.value}
              disabled={choice.disabled}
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
      else requestAnimationFrame(() => {
        if (!document.querySelector("dialog[open]")) setShown((n) => n + 1);
      });
    },
  };
}
