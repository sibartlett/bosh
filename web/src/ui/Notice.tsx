// Notices (DESIGN.md#notices): an icon, a bold first sentence and what to
// do. Good news on `tint`; trouble (busy, offline, waiting) on `well`;
// problems (wrong, refused, unavailable) on `danger-soft`; a caution to
// stop and decide (an app asking from outside the home) on `caution-soft`;
// a question to answer, not a fault (a proxy to trust), on `tint-soft`.
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useOutletContext } from "react-router";
import { Failure, isAdmin, type Me } from "../api";
import { triedAgain } from "../confirm/confirmation";
import { t } from "../i18n";
import { Button, buttonClass } from "./Button";
import { cx } from "./cx";
import { Icon, type IconName } from "./Icon";

export type NoticeTone = "good" | "trouble" | "problem" | "caution" | "question";

const tones: Record<NoticeTone, [string, IconName]> = {
  good: ["bg-tint text-primary-strong", "check"],
  trouble: ["bg-well text-ink", "clock"],
  problem: ["bg-danger-soft text-ink", "alert"],
  caution: ["border border-caution/40 bg-caution-soft text-ink", "alert"],
  question: ["bg-tint-soft text-ink", "info"],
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
  /** False when it's put in a live region already in the page, which says it. */
  live?: boolean;
  className?: string;
  /** Another icon than the tone's, where one says more. */
  icon?: IconName;
}) {
  const [look, toneIcon] = tones[props.tone];
  const icon = props.icon ?? toneIcon;
  return (
    <div
      role={props.live === false ? undefined : props.alert ? "alert" : "status"}
      className={cx("flex items-start gap-3 rounded-md px-4 py-3 text-base", look, props.className)}
    >
      <Icon
        name={icon}
        className={cx(
          "mt-0.5 size-5",
          props.tone === "problem" && "text-danger",
          props.tone === "caution" && "text-caution",
          props.tone === "question" && "text-primary-strong",
        )}
      />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <strong className="font-semibold">{props.title}</strong>
        {props.children}
        {props.action && <div className="mt-1">{props.action}</div>}
      </div>
    </div>
  );
}

/** A failure as an `Error`, for `Problem`: what isn't one says something went wrong. */
export function asError(error: unknown): Error {
  return error instanceof Error ? error : new Error(t("ui:notice.wentWrong"));
}

/** What went wrong, in the server's words, with Try again where it can help. */
export function Problem({ error, retry, className }: { error: Error; retry?: () => void; className?: string }) {
  const { t } = useTranslation("ui");
  const log = useLogLink(error);
  return (
    <Notice
      tone="problem"
      alert
      title={error.message}
      className={className}
      action={
        (retry || log) && (
          <div className="flex flex-wrap gap-2">
            {retry && (
              <Button
                kind="secondary"
                onClick={() => {
                  // What was refused for confirming, and cancelled, asks again: the person did.
                  triedAgain();
                  retry();
                }}
              >
                {t("notice.tryAgain")}
              </Button>
            )}
            {log && (
              <Link to={log} className={buttonClass("quiet")}>
                {t("notice.seeInLog")}
              </Link>
            )}
          </div>
        )
      }
    />
  );
}

/**
 * Where an administrator reads the lines of the request that failed
 * (Settings → Logs, specs/web.md#when-things-go-wrong): for the server's
 * own failures, which carry their request id.
 */
function useLogLink(error: Error): string | null {
  // The shell's outlet gives who's signed in; outside it, nobody.
  const me = useOutletContext<Me | undefined>() as Me | undefined | null;
  if (!(error instanceof Failure) || !error.requestId || error.status < 500) return null;
  if (!isAdmin(me)) return null;
  return `/settings/logs/request/${encodeURIComponent(error.requestId)}`;
}

/**
 * A page left as it was when asking the server again failed: a quiet
 * notice above it, with Retry, in a live region that's always in the page
 * so it's heard. Nothing when the server is out of reach: the server bar
 * says so, and asks again once it's back.
 */
export function Stale({ error, retry, className }: { error: Error | null; retry: () => void; className?: string }) {
  const { t } = useTranslation("ui");
  const shown = error !== null && !(error instanceof Failure && error.status === 0);
  return (
    <div role="status" className={shown ? className : undefined}>
      {shown && (
        <Notice
          tone="trouble"
          live={false}
          title={t("notice.stale")}
          action={
            <Button kind="secondary" icon="refresh" onClick={retry}>
              {t("notice.retry")}
            </Button>
          }
        >
          {error.message}
        </Notice>
      )}
    </div>
  );
}
