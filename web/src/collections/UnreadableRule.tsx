// A smart collection's or playlist's rule this version of the server can't
// read (DESIGN.md#states): a newer version wrote it, and the server went
// back. It stays as it is until it's given a new one, or an update reads it.
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { onTv } from "../shell/tv";
import { buttonClass, Notice } from "../ui";

/** The notice, for a live region that's always in the page, so it's heard. */
export function UnreadableRule({ action }: { action?: ReactNode }) {
  const { t } = useTranslation("collections");
  return (
    <Notice tone="trouble" icon="alert" live={false} title={t("unreadable.title")} action={action}>
      {t("unreadable.how")}
    </Notice>
  );
}

/**
 * On its page, in place of what it holds: Give it a new rule opens the
 * editor at `edit` on one. A TV edits none, so it only says so there.
 */
export function UnreadableRuleArea({ shown, edit }: { shown: boolean; edit: string }) {
  const { t } = useTranslation("collections");
  return (
    <div role="status">
      {shown && (
        <UnreadableRule
          action={
            !onTv() && (
              <Link className={buttonClass("secondary")} to={`${edit}?rule=1`}>
                {t("unreadable.newRule")}
              </Link>
            )
          }
        />
      )}
    </div>
  );
}
