// "Nothing here" (DESIGN.md#what-a-limited-profile-sees): what an address
// answers when it leads nowhere the profile can go, a work or library it
// doesn't see as much as one that doesn't exist, saying nothing of which.
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { buttonClass, EmptyState, usePageTitle } from "./ui";

export function NothingHere() {
  const { t } = useTranslation("browse");
  usePageTitle(t("nothingHere.title"));
  return (
    <EmptyState
      icon="search"
      title={t("nothingHere.title")}
      level={1}
      action={
        <Link to="/" className={buttonClass("secondary", "no-underline")}>
          {t("nothingHere.home")}
        </Link>
      }
    >
      {t("nothingHere.body")}
    </EmptyState>
  );
}
