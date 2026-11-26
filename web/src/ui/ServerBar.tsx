import { Trans, useTranslation } from "react-i18next";
import { Button } from "./Button";
import { Icon } from "./Icon";

/**
 * The server bar, under the top bar (DESIGN.md#progress-and-status-bars):
 * the server out of reach (what's on screen stays, and it retries, with
 * Try now), connected again, or a newer server (Reload, Later). The page
 * puts it in a polite live region that's always there, so it's heard.
 */
export type ServerState = "offline" | "back" | "newer";

export function ServerBar(props: {
  state: ServerState;
  /** Offline: tries now rather than waiting. */
  onRetry?: () => void;
  /** Offline: while a try is under way. */
  retrying?: boolean;
  /** Newer: loads the page again. */
  onReload?: () => void;
  /** Newer: hides the bar for now. */
  onLater?: () => void;
}) {
  const { t } = useTranslation("ui");
  const strong = <strong className="font-semibold" />;
  return (
    <div className="flex min-h-11 flex-wrap items-center gap-x-4 gap-y-1 border-b border-line bg-well px-gutter py-1.5 text-sm text-ink">
      {props.state === "offline" && (
        <>
          <Icon name="offline" className="size-5 text-caution" />
          <span className="flex-1">
            <Trans t={t} i18nKey="serverBar.offline" components={{ strong }} />
          </span>
          <Button kind="quiet" onClick={props.onRetry} busy={props.retrying && t("serverBar.trying")}>
            {t("serverBar.tryNow")}
          </Button>
        </>
      )}
      {props.state === "back" && (
        <>
          <Icon name="check" className="size-5 text-primary-soft" />
          <strong className="flex-1 font-semibold">{t("serverBar.back")}</strong>
        </>
      )}
      {props.state === "newer" && (
        <>
          <Icon name="refresh" className="size-5 text-primary-soft" />
          <span className="flex-1">
            <Trans t={t} i18nKey="serverBar.newer" components={{ strong }} />
          </span>
          <Button kind="quiet" onClick={props.onReload}>
            {t("serverBar.reload")}
          </Button>
          <Button kind="quiet" onClick={props.onLater}>
            {t("serverBar.later")}
          </Button>
        </>
      )}
    </div>
  );
}
