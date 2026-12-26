// What Account's pages share: an area's heading with the way back on
// phones, a dialog held open while its call is pending, and unlinking a
// way in, which can sign out the browsers it signed in.
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { AskFirst, CheckRow, cx, Icon, usePageTitle } from "../ui";

/** An area's heading and its line, with the way back to the list on phones (or to `back`). */
export function AccountHead(props: { title: string; line?: ReactNode; back?: { to: string; label: string } }) {
  const { t } = useTranslation("account");
  const back = props.back ?? { to: "/account", label: t("title") };
  usePageTitle(t("window", { area: props.title }));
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

/**
 * Unlinking a way in (a Tailscale user), asked first: what it means, and,
 * where it signed in browsers still signed in, whether to sign them out too.
 */
export function UnlinkAsk(props: {
  title: string;
  confirm: string;
  busy: string | false;
  error: unknown;
  /** The browsers it signed in, still signed in; none, and nothing's asked of them. */
  sessions: number;
  signOut: { label: string; hint: string };
  onConfirm: (signOut: boolean) => void;
  onCancel: () => void;
  children: ReactNode;
}) {
  const [out, setOut] = useState(false);
  return (
    <AskFirst
      title={props.title}
      confirm={props.confirm}
      kind="primary"
      busy={props.busy}
      error={props.error}
      onConfirm={() => props.onConfirm(out)}
      onCancel={props.onCancel}
    >
      {props.children}
      {props.sessions > 0 && (
        <CheckRow
          className="mt-4"
          label={props.signOut.label}
          hint={props.signOut.hint}
          checked={out}
          off={!!props.busy}
          onChange={setOut}
        />
      )}
    </AskFirst>
  );
}
