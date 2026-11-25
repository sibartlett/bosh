// Notices (DESIGN.md#notices): an icon, a bold first sentence and what to
// do. Good news on `tint`; trouble (busy, offline, waiting) on `well`;
// problems (wrong, refused, unavailable) on `danger-soft`.
import type { ReactNode } from "react";
import { Failure } from "../api";
import { Button } from "./Button";
import { cx } from "./cx";
import { Icon, type IconName } from "./Icon";

export type NoticeTone = "good" | "trouble" | "problem";

const tones: Record<NoticeTone, [string, IconName]> = {
  good: ["bg-tint text-primary-strong", "check"],
  trouble: ["bg-well text-ink", "clock"],
  problem: ["bg-danger-soft text-ink", "alert"],
};

export function Notice(props: {
  tone: NoticeTone;
  /** The first sentence, in bold. */
  title: ReactNode;
  children?: ReactNode;
  /** The one useful thing to do about it. */
  action?: ReactNode;
  /** An error the person caused, announced at once; else said politely. */
  alert?: boolean;
  className?: string;
}) {
  const [look, icon] = tones[props.tone];
  return (
    <div
      role={props.alert ? "alert" : "status"}
      className={cx("flex items-start gap-3 rounded-md px-4 py-3 text-base", look, props.className)}
    >
      <Icon name={icon} className={cx("mt-0.5 size-5", props.tone === "problem" && "text-danger")} />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <strong className="font-semibold">{props.title}</strong>
        {props.children}
        {props.action && <div className="mt-1">{props.action}</div>}
      </div>
    </div>
  );
}

/** What went wrong, in the server's words, with Try again where it can help. */
export function Problem({ error, retry, className }: { error: Error; retry?: () => void; className?: string }) {
  return (
    <Notice
      tone="problem"
      alert
      title={error.message}
      className={className}
      action={
        retry && (
          <Button kind="secondary" onClick={retry}>
            Try again
          </Button>
        )
      }
    />
  );
}

/**
 * A page left as it was when asking the server again failed: a quiet
 * notice above it, with Retry. Nothing when the server is out of reach:
 * the server bar says so, and asks again once it's back.
 */
export function Stale({ error, retry, className }: { error: Error | null; retry: () => void; className?: string }) {
  if (!error || (error instanceof Failure && error.status === 0)) return null;
  return (
    <Notice
      tone="trouble"
      title="This page couldn't be brought up to date."
      className={className}
      action={
        <Button kind="secondary" icon="refresh" onClick={retry}>
          Retry
        </Button>
      }
    >
      {error.message}
    </Notice>
  );
}
