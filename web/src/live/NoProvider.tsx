// Live TV with no provider: what Settings → Live TV's pages and Live TV
// itself show an administrator. Apart from Providers.tsx, so Live TV's page
// brings no more of Settings with it.
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { buttonClass, EmptyState, Icon } from "../ui";

/** No provider yet: what Live TV is, and Add a provider (DESIGN.md#live-tv, "No provider"). */
export function NoProvider({ level }: { level?: 1 | 2 }) {
  const { t } = useTranslation("live");
  return (
    <EmptyState
      level={level}
      icon="antenna"
      title={t("none.title")}
      action={
        <Link className={buttonClass("primary")} to="/settings/live-tv/providers/new">
          <Icon name="plus" className="size-5" />
          {t("providers.add")}
        </Link>
      }
    >
      {t("none.line")}
    </EmptyState>
  );
}
